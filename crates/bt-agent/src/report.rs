//! What happened in a validation, in one bounded answer: the outcome, every error with its
//! cause (script errors with their source line, failed transactions with the page they left,
//! failed requests with their exchange), the transactions with their request counts, and the
//! engine log. The same shape for a run the agent started and for the one Studio shows.
//!
//! Shape (`run_status`, `validate` with `wait`; documented in the guide):
//! `{source, state, exit, outcome, counts, errors[], moreErrors?, transactions[],
//!   moreTransactions?, log[], moreLog?, summary?, unfinishedRequest?, captureLimits?, trimmed?,
//!   next}`. `errors[]` entries have a `kind`: `script` (message, flow, transaction, location
//! {file, line, code?}; `transaction` null with a `note` when the run does not link it to
//! one), `transaction` (error, url, flow, location?, page {title, text},
//! screenshot {path, width, height} | {note}), `request` (method, url, status, error, ms,
//! flow, transaction, and for the first ones requestHeaders, responseHeaders, responseBody
//! {text, totalBytes, more}), `engine` (an error line of the run's log). Every entry that is an
//! event has its `index` for `run_event`. A failed browser transaction or browser request
//! carries `console`: the browser console lines of that transaction (errors) or that mention
//! the request's URL. `console {errors, warnings, entries[], more?}` lists the validation's
//! browser console, errors first. A browser transaction's entry in `transactions[]` has `page`
//! when the validation measured it: `{cpuMs, scriptMs, layoutMs, styleMs, blockingMs, longFrames,
//! worst {ms, blockingMs, cause?}, elements, nodes, listeners, heapMb}`, each left out when not
//! known (the main thread's time in the transaction, the long animation frames that blocked it
//! and the state of its first page at its end; `worst` is the frame with the most blocking).

use serde_json::{Value, json};
use std::path::Path;

/// The answer is kept under this many bytes: details go first, the errors' lines last.
pub const REPORT_BYTES: usize = 24 * 1024;
/// Errors listed; failed requests whose headers and body excerpt are shown.
const ERRORS: usize = 20;
const DETAILED: usize = 3;
const TRANSACTIONS: usize = 40;
const LOG_LINES: usize = 40;

fn short(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… ({} bytes)", &text[..end], text.len())
}

/// A log line's level: a diagnostic's severity, else what the line says of itself.
pub fn level(event: &Value) -> &'static str {
    if event["type"] == "diagnostic" {
        return match event["severity"].as_str() {
            Some("warning" | "warn") => "warn",
            Some("info") => "info",
            _ => "error",
        };
    }
    if let Some(level) = event["level"].as_str() {
        return match level {
            "error" => "error",
            "warn" => "warn",
            _ => "info",
        };
    }
    let message = event["message"].as_str().unwrap_or("").to_ascii_lowercase();
    let message = message.trim_start();
    if message.starts_with("[error]")
        || message.starts_with("error")
        || message.contains(": error:")
        || message.contains("panicked")
    {
        "error"
    } else if message.starts_with("[warn")
        || message.starts_with("warn")
        || message.contains(": warning:")
    {
        "warn"
    } else {
        "info"
    }
}

/// Whether an event is a line of the run's log.
pub fn is_log(event: &Value) -> bool {
    !matches!(
        event["type"].as_str(),
        Some(
            "sample"
                | "tick"
                | "requestStart"
                | "summary"
                | "flow"
                | "browserMark"
                | "browserConsole"
                | "browserStats"
                | "browserLongFrame"
                | "held"
                | "paused"
                | "resumed"
        )
    ) && event["message"].is_string()
}

/// The log line of an event: `level: [name: ]message`.
pub fn log_line(event: &Value, max: usize) -> String {
    let message = event["message"].as_str().unwrap_or("");
    let message = match event["name"].as_str() {
        Some(name) if event["type"] == "diagnostic" => format!("{name}: {message}"),
        _ => message.to_owned(),
    };
    format!("{}: {}", level(event), short(message.trim_end(), max))
}

/// The run's log, bounded: every error line (up to `max`), then the latest other lines while
/// they fit, in run order. Returns the lines and how many were left out.
fn log(events: &[Value], max: usize, quiet: bool) -> (Vec<String>, usize) {
    let lines: Vec<(usize, &Value)> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| is_log(e))
        .filter(|(_, e)| !quiet || level(e) != "info")
        .collect();
    let errors = lines.iter().filter(|(_, e)| level(e) == "error").count();
    let mut room = max.saturating_sub(errors.min(max));
    let mut keep = vec![false; lines.len()];
    let mut kept_errors = 0;
    for (i, (_, e)) in lines.iter().enumerate() {
        if level(e) == "error" && kept_errors < max {
            keep[i] = true;
            kept_errors += 1;
        }
    }
    for (i, _) in lines.iter().enumerate().rev() {
        if room == 0 {
            break;
        }
        if !keep[i] {
            keep[i] = true;
            room -= 1;
        }
    }
    let shown: Vec<String> = lines
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|((_, e), _)| log_line(e, 600))
        .collect();
    let left = lines.len() - shown.len();
    (shown, left)
}

const CONSOLE: usize = 15;
const CONSOLE_TEXT: usize = 400;

fn is_console(event: &Value) -> bool {
    event["type"] == "browserConsole"
}

fn console_line(i: usize, e: &Value) -> Value {
    let mut line = json!({"index":i,"level":e["level"],"source":e["source"],"text":short(e["text"].as_str().unwrap_or(""), CONSOLE_TEXT)});
    if e["transaction"].is_string() {
        line["transaction"] = e["transaction"].clone();
    }
    if let Some(url) = e["url"].as_str().filter(|u| !u.is_empty()) {
        line["url"] = short(url, 300).into();
    }
    line
}

/// The validation's browser console, bounded: errors first, then warnings, then the rest, each
/// group in run order. None without any.
fn console(events: &[Value]) -> Option<Value> {
    let all: Vec<usize> = (0..events.len())
        .filter(|&i| is_console(&events[i]))
        .collect();
    if all.is_empty() {
        return None;
    }
    let level = |i: &usize| events[*i]["level"].as_str().unwrap_or("");
    let count = |l: &str| all.iter().filter(|i| level(i) == l).count();
    let mut ordered: Vec<usize> = all.clone();
    ordered.sort_by_key(|i| match level(i) {
        "error" => 0,
        "warning" => 1,
        _ => 2,
    });
    let entries: Vec<Value> = ordered
        .iter()
        .take(CONSOLE)
        .map(|&i| console_line(i, &events[i]))
        .collect();
    let mut out = json!({"errors":count("error"),"warnings":count("warning"),"entries":entries});
    if all.len() > CONSOLE {
        out["more"] = (all.len() - CONSOLE).into();
    }
    Some(out)
}

/// Console lines of `events` that `keep` accepts, at most `max`, errors first.
fn console_of(events: &[Value], max: usize, keep: impl Fn(&Value) -> bool) -> Option<Value> {
    let mut found: Vec<usize> = (0..events.len())
        .filter(|&i| is_console(&events[i]) && keep(&events[i]))
        .collect();
    found.sort_by_key(|&i| events[i]["level"] != "error");
    (!found.is_empty()).then(|| {
        json!(
            found
                .iter()
                .take(max)
                .map(|&i| console_line(i, &events[i]))
                .collect::<Vec<_>>()
        )
    })
}

fn is_request(event: &Value) -> bool {
    event["type"] == "sample" && !matches!(event["kind"].as_str(), Some("transaction" | "custom"))
}
fn failed(event: &Value) -> bool {
    event["type"] == "sample" && event["ok"] == false
}
fn transaction(event: &Value) -> bool {
    event["type"] == "sample" && event["kind"] == "transaction"
}

/// Where the project's source says an error was thrown: the `    at path:line` line the engine
/// adds to a script error. Returns the message without it, and the place.
pub fn split_location(message: &str) -> (String, Option<(String, u64)>) {
    let trimmed = message.trim_end();
    if let Some((rest, last)) = trimmed.rsplit_once('\n')
        && let Some(place) = last.trim().strip_prefix("at ")
        && let Some((file, line)) = place.rsplit_once(':')
        && let Ok(line) = line.parse::<u64>()
        && !file.contains(' ')
    {
        return (rest.trim_end().to_owned(), Some((file.to_owned(), line)));
    }
    (trimmed.to_owned(), None)
}

/// What the report knows beyond the events: the project folder, to read the line an error
/// points at, and where to write screenshots of failed transactions (none for Studio's run,
/// whose snapshot has no image bytes).
pub struct Context<'a> {
    pub project: Option<&'a Path>,
    pub screenshots: Option<&'a Path>,
}

/// The largest source file whose line the report reads.
const SOURCE_BYTES: u64 = 1024 * 1024;
/// What a project's own source files end with.
const SOURCE_EXTENSIONS: [&str; 6] = ["ts", "mts", "cts", "js", "mjs", "cjs"];

/// Line `line` of `file`, a path the engine wrote in run output: read only when it names one
/// of the project's own source files. It is relative to the project (no root, drive, `..` or
/// `.`), stays inside the project after symlinks are resolved, is a regular file with a source
/// extension outside `node_modules` and `.bt`, and is at most [`SOURCE_BYTES`].
fn source_line(project: &Path, file: &str, line: u64) -> Option<String> {
    use std::path::Component;
    let relative = Path::new(file);
    if line == 0
        || file.is_empty()
        || file.contains('\\')
        || file.contains('\0')
        || !relative
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
        || relative
            .components()
            .any(|c| matches!(c.as_os_str().to_str(), Some("node_modules" | ".bt")))
        || !relative
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| SOURCE_EXTENSIONS.contains(&e))
    {
        return None;
    }
    let root = project.canonicalize().ok()?;
    let path = root.join(relative).canonicalize().ok()?;
    if !path.starts_with(&root) {
        return None;
    }
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > SOURCE_BYTES {
        return None;
    }
    let mut text = String::new();
    use std::io::Read;
    std::fs::File::open(&path)
        .ok()?
        .take(SOURCE_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    let code = text.lines().nth(usize::try_from(line - 1).ok()?)?;
    Some(short(code.trim(), 200))
}

/// Where an error was thrown: the file and line as text, and the line's code when the file is
/// one of the project's sources (see [`source_line`]).
fn location(context: &Context, file: &str, line: u64) -> Value {
    let mut out = json!({"file":short(file, 300),"line":line});
    if let Some(code) = context
        .project
        .and_then(|project| source_line(project, file, line))
    {
        out["code"] = code.into();
    }
    out
}

/// The flow an event belongs to: its own `flowName`, else the last flow the run announced.
fn flows(events: &[Value]) -> Vec<Value> {
    let mut current = Value::Null;
    events
        .iter()
        .map(|e| {
            if e["type"] == "flow" {
                current = e["name"].clone();
            }
            if e["flowName"].is_string() {
                e["flowName"].clone()
            } else {
                current.clone()
            }
        })
        .collect()
}

/// Decodes standard base64 (a screenshot's `base64`).
fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut bits, mut count) = (0u32, 0);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' => continue,
            _ => return None,
        } as u32;
        bits = bits << 6 | value;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    Some(out)
}

/// A failed transaction's screenshot, as a file the agent can open: written to `dir` as
/// `<index>.<ext>`. Never the image bytes themselves.
fn screenshot(context: &Context, index: usize, shot: &Value) -> Value {
    let mut out = json!({"width":shot["width"],"height":shot["height"]});
    let ext = match shot["mimeType"].as_str() {
        Some("image/png") => "png",
        Some("image/webp") => "webp",
        _ => "jpg",
    };
    match (context.screenshots, shot["base64"].as_str()) {
        (Some(dir), Some(data)) => {
            let path = dir.join(format!("{index}.{ext}"));
            // Written only inside the project: a `.bt` or `.bt/validation` that is a symlink
            // out of it is refused, as is a file of that name that is a symlink.
            let inside = |dir: &Path| {
                context.project.is_none_or(|project| {
                    match (project.canonicalize(), dir.canonicalize()) {
                        (Ok(root), Ok(dir)) => dir.starts_with(root),
                        _ => false,
                    }
                })
            };
            match base64(data).map(|bytes| {
                std::fs::create_dir_all(dir)?;
                let linked = std::fs::symlink_metadata(&path)
                    .is_ok_and(|m| m.file_type().is_symlink());
                if !inside(dir) || linked {
                    return Err(std::io::Error::other("outside the project"));
                }
                std::fs::write(&path, bytes)
            }) {
                Some(Ok(())) => out["path"] = path.to_string_lossy().into_owned().into(),
                _ => out["note"] = "the screenshot could not be written".into(),
            }
        }
        (None, _) => {
            out["note"] =
                "Studio shows screenshot metadata here. The listed run_screenshot arguments let you view the image if helpful."
                    .into()
        }
        (Some(_), None) => out["note"] = "the screenshot was larger than 1 MiB and not kept".into(),
    }
    out
}

/// How a validation's process ended: what to show, and whether it succeeded. The text is the
/// platform's (`exit status: 0`, on Windows `exit code: 0`), so success is not read from it.
#[derive(Clone, Debug)]
pub struct Exit {
    pub text: String,
    pub ok: bool,
}

impl Exit {
    /// The exit of a process that ended by itself.
    pub fn of(status: std::process::ExitStatus) -> Self {
        Self {
            text: status.to_string(),
            ok: status.success(),
        }
    }

    /// An exit code reported without its process.
    pub fn code(code: i64) -> Self {
        Self {
            text: format!("exit status: {code}"),
            ok: code == 0,
        }
    }

    /// An end that is not the process's own: stopped, or out of time.
    pub fn failed(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ok: false,
        }
    }
}

/// The report of a validation's events. `state` is running, draining or finished; `exit` the
/// process's exit, when it has one.
pub fn report(
    events: &[Value],
    source: &str,
    state: &str,
    exit: Option<&Exit>,
    limits: Option<Value>,
    context: &Context,
) -> Value {
    let flow_of = flows(events);
    let request_counts = RequestCounts::new(events);
    let requests = events.iter().filter(|e| is_request(e)).count();
    let requests_failed = events.iter().filter(|e| is_request(e) && failed(e)).count();
    let transactions = events.iter().filter(|e| transaction(e)).count();
    let transactions_failed = events
        .iter()
        .filter(|e| transaction(e) && failed(e))
        .count();
    let diagnostics: Vec<usize> = (0..events.len())
        .filter(|&i| events[i]["type"] == "diagnostic" && level(&events[i]) == "error")
        .collect();

    // A script error goes with the failed transaction it came out of: the one whose sample
    // has the `transactionId` the engine gave the diagnostic. Nothing else links them (names
    // repeat, flows and branches interleave, retries repeat), so without that id the error is
    // listed on its own as not attributed.
    let mut paired: Vec<Option<(String, Option<(String, u64)>)>> = vec![None; events.len()];
    let mut standalone = Vec::new();
    for &d in &diagnostics {
        let (message, place) = split_location(events[d]["message"].as_str().unwrap_or(""));
        let id = events[d]["transactionId"].as_str();
        let of = id.and_then(|id| {
            (0..events.len()).find(|&t| {
                transaction(&events[t])
                    && failed(&events[t])
                    && paired[t].is_none()
                    && events[t]["transactionId"].as_str() == Some(id)
            })
        });
        match of {
            Some(t) => paired[t] = Some((message, place)),
            None => standalone.push((d, message, place)),
        }
    }

    let mut errors = Vec::new();
    let mut detailed = 0;
    for (i, e) in events.iter().enumerate() {
        if transaction(e) && failed(e) {
            let own = e["error"].as_str().filter(|t| !t.is_empty());
            match (&paired[i], own) {
                (Some((message, place)), None) => {
                    let mut entry = json!({"kind":"script","index":i,"flow":flow_of[i],"transaction":e["name"],"message":short(message, 1500)});
                    if let Some((file, line)) = place {
                        entry["location"] = location(context, file, *line);
                    }
                    if let Some(id) = e["transactionId"].as_str()
                        && let Some(lines) = console_of(events, 5, |c| {
                            c["transactionId"] == id && c["level"] == "error"
                        })
                    {
                        entry["console"] = lines;
                    }
                    errors.push(entry);
                }
                // A transaction that failed with a failure inside it, which is listed.
                (None, None) if events[..i].iter().any(|c| failed(c) && inside(c, e)) => {}
                _ => {
                    let mut entry = json!({"kind":"transaction","index":i,"flow":flow_of[i],"name":e["name"],"error":own.map(|t| short(t, 1500)),"ms":e["ms"]});
                    if let Some(Some((file, line))) = paired[i].as_ref().map(|(_, p)| p) {
                        entry["location"] = location(context, file, *line);
                    }
                    if e["protocol"] == "browser" || e["screenshot"].is_object() {
                        let mut page = json!({"url":e["url"]});
                        if let Some(p) = e["page"].as_object() {
                            page["title"] = p.get("title").cloned().unwrap_or(Value::Null);
                            if let Some(text) = p.get("text").and_then(Value::as_str) {
                                page["text"] = short(text, 1000).into();
                            }
                        }
                        entry["page"] = page;
                        if e["screenshot"].is_object() {
                            if let Some(args) = crate::results::screenshot_args(i, e) {
                                entry["run_screenshot"] = args;
                            }
                            entry["screenshot"] = screenshot(context, i, &e["screenshot"]);
                        }
                    } else if !e["url"].is_null() {
                        entry["url"] = e["url"].clone();
                    }
                    // What the page logged as errors while it ran.
                    if let Some(id) = e["transactionId"].as_str()
                        && let Some(lines) = console_of(events, 5, |c| {
                            c["transactionId"] == id && c["level"] == "error"
                        })
                    {
                        entry["console"] = lines;
                    }
                    if request_counts.of(e).0 == 0 {
                        entry["note"] = "no request was sent in this transaction".into();
                    }
                    errors.push(entry);
                }
            }
        } else if is_request(e) && failed(e) {
            let mut entry = crate::results::line(i, e);
            if let Some(o) = entry.as_object_mut() {
                o.remove("type");
                o.remove("ok");
            }
            entry["kind"] = "request".into();
            entry["flow"] = flow_of[i].clone();
            // A request of the browser: it failed only itself, not its transaction or the
            // validation, which fail only by what the flow throws.
            if e["resourceType"].is_string() {
                entry["browser"] = true.into();
                // The console's word on it (Chromium explains a CORS refusal only there).
                if let Some(url) = e["url"].as_str().filter(|u| !u.is_empty())
                    && let Some(lines) = console_of(events, 3, |c| {
                        c["url"].as_str() == Some(url)
                            || c["text"].as_str().is_some_and(|t| t.contains(url))
                    })
                {
                    entry["console"] = lines;
                }
            }
            if detailed < DETAILED {
                detailed += 1;
                for k in ["requestHeaders", "responseHeaders"] {
                    if let Some(h) = e[k].as_str().filter(|h| !h.is_empty()) {
                        entry[k] = short(h, 1500).into();
                    }
                }
                if let Some(b) = e["requestBody"].as_str().filter(|b| !b.is_empty()) {
                    entry["requestBody"] = short(b, 500).into();
                }
                if let Some(b) = e["responseBody"].as_str() {
                    let mut body = json!({"text":short(b, 1500),"totalBytes":b.len()});
                    if b.len() > 1500 {
                        body["more"] = true.into();
                    }
                    entry["responseBody"] = body;
                }
            }
            errors.push(entry);
        }
    }
    for (d, message, place) in standalone {
        let mut entry = json!({"kind":"script","index":d,"flow":flow_of[d],"transaction":Value::Null,"message":short(&message, 1500)});
        entry["note"] = match (events[d]["transactionId"].as_str(), events[d]["transaction"].as_str()) {
            (Some(_), Some(name)) => format!("Not attributed: it came out of transaction {name}, whose result is not among these events.").into(),
            (Some(_), None) => "Not attributed: the transaction it came out of is not among these events.".into(),
            _ => "Not attributed to a transaction: it was raised outside one, or the run does not say which.".into(),
        };
        if let Some((file, line)) = place {
            entry["location"] = location(context, &file, line);
        }
        errors.push(entry);
    }
    // A run that ended in an error of its own (the project does not check, the browser did not
    // start): its error lines are its errors.
    if events.iter().all(|e| e["type"] != "sample") {
        for (i, e) in events.iter().enumerate() {
            if is_log(e) && e["type"] != "diagnostic" && level(e) == "error" {
                errors.push(json!({"kind":"engine","index":i,"message":short(e["message"].as_str().unwrap_or(""), 1500)}));
            }
        }
    }
    errors.sort_by_key(|e| e["index"].as_u64().unwrap_or(0));
    let failing = errors.iter().any(|e| e["browser"] != true);
    let more_errors = errors.len().saturating_sub(ERRORS);
    errors.truncate(ERRORS);

    let more_tx = events
        .iter()
        .filter(|e| transaction(e))
        .count()
        .saturating_sub(TRANSACTIONS);
    let page_stats = PageStats::new(events);
    let tx_lines: Vec<Value> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| transaction(e))
        .take(TRANSACTIONS)
        .map(|(i, e)| {
            let (count, failed_count) = request_counts.of(e);
            let mut line = json!({"index":i,"flow":flow_of[i],"name":e["name"],"ok":e["ok"],"ms":e["ms"].as_f64().map(|ms| (ms * 10.0).round() / 10.0),"requests":count});
            if let Some(args) = crate::results::screenshot_args(i, e) {
                line["run_screenshot"] = args;
            }
            if failed_count > 0 {
                line["requestsFailed"] = failed_count.into();
            }
            if !e["transaction"].is_null() {
                line["parent"] = e["transaction"].clone();
            }
            if let Some(page) = page_stats.of(e) {
                line["page"] = page;
            }
            line
        })
        .collect();

    let passed = !failing && exit.is_none_or(|e| e.ok);
    let outcome = if state == "running" || state == "draining" {
        "running"
    } else if passed {
        "passed"
    } else {
        "failed"
    };
    let (log_lines, more_log) = log(events, LOG_LINES, outcome == "passed");
    let mut out = json!({
        "source":source,"state":state,"exit":exit.map(|e| e.text.as_str()),"outcome":outcome,
        "counts":{"events":events.len(),"requests":requests,"requestsFailed":requests_failed,"transactions":transactions,"transactionsFailed":transactions_failed,"scriptErrors":diagnostics.len()},
    });
    if !errors.is_empty() {
        out["errors"] = json!(errors);
    }
    if more_errors > 0 {
        out["moreErrors"] = more_errors.into();
    }
    out["transactions"] = json!(tx_lines);
    if more_tx > 0 {
        out["moreTransactions"] = more_tx.into();
    }
    if let Some(console) = console(events) {
        out["console"] = console;
    }
    if !log_lines.is_empty() {
        out["log"] = json!(log_lines);
    }
    if more_log > 0 {
        out["moreLog"] = more_log.into();
    }
    if let Some(summary) = events.iter().rev().find(|e| e["type"] == "summary") {
        out["summary"] = json!({"requests":summary["requests"],"errors":summary["errors"],"scriptErrors":summary["scriptErrors"],"seconds":summary["seconds"]});
    }
    if let Some(limits) = limits {
        out["captureLimits"] = limits;
    }
    if let Some(unfinished) = unfinished(events)
        && state != "running"
    {
        out["unfinishedRequest"] = unfinished;
    }
    out["next"] = json!(match outcome {
        "running" => "Still running: call run_status again (it stays short).",
        "passed" =>
            "Passed. run_events lists the requests (transaction: <name> for one transaction's waterfall); run_event {index} reads one.",
        _ =>
            "Each error has its event `index`: run_event {index} reads a request or transaction in full (headers, bodies in windows); run_events {transaction} lists a transaction's requests; run_log {level} reads the log. If seeing the page would help explain a failure, you can inspect that transaction’s screenshot with the listed run_screenshot arguments.",
    });
    fit(out)
}

/// Whether `event` ran inside transaction `tx`: a request by the transaction's id, a nested
/// transaction (whose id is its own) by the name of its parent and starting within it. Without
/// an id (an older engine), by name.
fn inside(event: &Value, tx: &Value) -> bool {
    let id = &tx["transactionId"];
    if !id.is_string() {
        return event["transaction"] == tx["name"];
    }
    if transaction(event) {
        let start = |e: &Value| e["startMs"].as_f64();
        event["transaction"] == tx["name"]
            && event["flowName"] == tx["flowName"]
            && matches!((start(event), start(tx)), (Some(a), Some(b)) if a >= b)
    } else {
        event["transactionId"] == *id
    }
}

/// How many requests (and failed ones) ran in each transaction, counted in one pass over the
/// events: by the transaction's id, and by its name for a transaction without one.
#[derive(Default)]
struct RequestCounts<'a> {
    by_id: std::collections::HashMap<&'a str, (usize, usize)>,
    by_name: std::collections::HashMap<Option<&'a str>, (usize, usize)>,
}

impl<'a> RequestCounts<'a> {
    fn new(events: &'a [Value]) -> Self {
        let mut counts = Self::default();
        for e in events.iter().filter(|e| is_request(e)) {
            let bad = usize::from(failed(e));
            let add = |(all, failed): &mut (usize, usize)| {
                *all += 1;
                *failed += bad;
            };
            if let Some(id) = e["transactionId"].as_str() {
                add(counts.by_id.entry(id).or_default());
            }
            if e["transaction"].is_string() || e["transaction"].is_null() {
                add(counts.by_name.entry(e["transaction"].as_str()).or_default());
            }
        }
        counts
    }

    /// The requests of transaction `tx`: all of them, and those that failed.
    fn of(&self, tx: &Value) -> (usize, usize) {
        match tx["transactionId"].as_str() {
            Some(id) => self.by_id.get(id),
            None => self.by_name.get(&tx["name"].as_str()),
        }
        .copied()
        .unwrap_or_default()
    }
}

/// A number rounded to whole units, as JSON; None when it is not a number.
fn whole(value: &Value) -> Option<Value> {
    value.as_f64().map(|n| json!(n.round() as i64))
}

/// The last path segment of a script's URL: `https://x.test/js/app.js?v=3` is `app.js`.
fn url_file(url: &str) -> Option<&str> {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let path = path.trim_end_matches('/');
    let file = path.rsplit('/').next().unwrap_or("");
    (!file.is_empty() && !file.ends_with(':')).then_some(file)
}

/// What a long frame's longest script was, in a few words: its function, else its invoker,
/// and the file of its URL (`hydrate · app.js`). None without scripts or names.
fn frame_cause(frame: &Value) -> Option<String> {
    let script = frame["scripts"].as_array()?.iter().max_by(|a, b| {
        let d = |s: &Value| s["durationMs"].as_f64().unwrap_or(0.0);
        // The first of equally long ones (the list is longest first).
        d(a).total_cmp(&d(b)).then(std::cmp::Ordering::Greater)
    })?;
    let text = |key: &str| script[key].as_str().filter(|t| !t.is_empty());
    let parts: Vec<String> = [
        text("function").or(text("invoker")).map(|t| short(t, 60)),
        text("url").and_then(url_file).map(|f| short(f, 60)),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// The page stats of each transaction, by its id: its `browserStats` and its long frames.
/// Long frames without a `transactionId` belong to no transaction and are left out.
#[derive(Default)]
struct PageStats<'a> {
    stats: std::collections::HashMap<&'a str, &'a Value>,
    frames: std::collections::HashMap<&'a str, Vec<&'a Value>>,
}

impl<'a> PageStats<'a> {
    fn new(events: &'a [Value]) -> Self {
        let mut found = Self::default();
        for e in events {
            let Some(id) = e["transactionId"].as_str() else {
                continue;
            };
            match e["type"].as_str() {
                Some("browserStats") => {
                    found.stats.insert(id, e);
                }
                Some("browserLongFrame") => found.frames.entry(id).or_default().push(e),
                _ => {}
            }
        }
        found
    }

    /// The compact `page` object of transaction `tx`; None when it has neither.
    fn of(&self, tx: &Value) -> Option<Value> {
        let id = tx["transactionId"].as_str()?;
        let stats = self.stats.get(id).copied();
        let frames = self.frames.get(id).filter(|f| !f.is_empty());
        if stats.is_none() && frames.is_none() {
            return None;
        }
        let mut page = serde_json::Map::new();
        let mut put = |key: &str, value: Option<Value>| {
            if let Some(value) = value {
                page.insert(key.to_owned(), value);
            }
        };
        if let Some(stats) = stats {
            put("cpuMs", whole(&stats["cpu"]["taskMs"]));
            put("scriptMs", whole(&stats["cpu"]["scriptMs"]));
            put("layoutMs", whole(&stats["cpu"]["layoutMs"]));
            put("styleMs", whole(&stats["cpu"]["styleMs"]));
        }
        if let Some(frames) = frames {
            let blocking = |f: &Value| f["blockingMs"].as_f64().unwrap_or(0.0);
            let total: f64 = frames.iter().map(|f| blocking(f)).sum();
            put("blockingMs", Some(json!(total.round() as i64)));
            put("longFrames", Some(json!(frames.len())));
            let worst = frames.iter().copied().fold(frames[0], |best, f| {
                if blocking(f) > blocking(best) {
                    f
                } else {
                    best
                }
            });
            let mut entry =
                json!({"ms":whole(&worst["durationMs"]),"blockingMs":whole(&worst["blockingMs"])});
            if let Some(cause) = frame_cause(worst) {
                entry["cause"] = cause.into();
            }
            put("worst", Some(entry));
        }
        if let Some(first) = stats.and_then(|s| s["pages"].get(0)) {
            put("elements", first["elements"].as_u64().map(Into::into));
            put("nodes", first["nodes"].as_u64().map(Into::into));
            put("listeners", first["listeners"].as_u64().map(Into::into));
            put(
                "heapMb",
                first["heapUsed"]
                    .as_f64()
                    .map(|b| json!((b / 1048576.0 * 10.0).round() / 10.0)),
            );
        }
        (!page.is_empty()).then(|| Value::Object(page))
    }
}

/// A request announced but never finished: what the run was doing when it ended.
fn unfinished(events: &[Value]) -> Option<Value> {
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
    open.last().map(|(i, name)| json!({"index":i,"name":name,"note":"Started but no result was written: the run ended (exit, crash, timeout or stop) during this request. Check `log` and the exit code."}))
}

/// The report within [`REPORT_BYTES`]: detail goes first (bodies, headers, page text), then
/// list entries from the end; errors' own lines stay.
fn fit(mut out: Value) -> Value {
    let size = |v: &Value| v.to_string().len();
    if size(&out) <= REPORT_BYTES {
        return out;
    }
    out["trimmed"] =
        "Shortened to fit: read the rest with run_event {index}, run_events and run_log.".into();
    let strip: [(&str, &[&str]); 3] = [
        ("errors", &["requestBody", "requestHeaders"]),
        ("errors", &["responseHeaders"]),
        ("errors", &["responseBody"]),
    ];
    for (list, keys) in strip {
        if let Some(items) = out[list].as_array_mut() {
            for item in items.iter_mut().rev() {
                for key in keys {
                    if let Some(o) = item.as_object_mut() {
                        o.remove(*key);
                    }
                }
            }
        }
        if size(&out) <= REPORT_BYTES {
            return out;
        }
    }
    // The console's later lines (warnings and the rest come after the errors).
    while size(&out) > REPORT_BYTES
        && out["console"]["entries"]
            .as_array()
            .is_some_and(|a| a.len() > 3)
    {
        if let Some(items) = out["console"]["entries"].as_array_mut() {
            items.pop();
        }
        out["console"]["more"] = (out["console"]["more"].as_u64().unwrap_or(0) + 1).into();
    }
    // The page stats of the transactions, the later ones first: their worst frame, then all.
    let count = out["transactions"].as_array().map_or(0, Vec::len);
    for drop in ["worst", "page"] {
        for i in (0..count).rev() {
            if size(&out) <= REPORT_BYTES {
                return out;
            }
            match drop {
                "worst" => {
                    if let Some(page) = out["transactions"][i]["page"].as_object_mut() {
                        page.remove("worst");
                    }
                }
                _ => {
                    if let Some(line) = out["transactions"][i].as_object_mut() {
                        line.remove("page");
                    }
                }
            }
        }
    }
    for list in ["transactions", "log", "errors"] {
        while size(&out) > REPORT_BYTES && out[list].as_array().is_some_and(|a| a.len() > 1) {
            if let Some(items) = out[list].as_array_mut() {
                // The log keeps its first lines (errors come first), the others theirs.
                items.pop();
            }
            let key = match list {
                "transactions" => "moreTransactions",
                "log" => "moreLog",
                _ => "moreErrors",
            };
            out[key] = (out[key].as_u64().unwrap_or(0) + 1).into();
        }
    }
    out
}

/// The requests of one transaction as text lines: the waterfall.
pub fn waterfall(events: &[Value], name: &str) -> Value {
    let txs: Vec<(usize, &Value)> = events
        .iter()
        .enumerate()
        .filter(|(_, e)| transaction(e) && (e["name"] == name || e["transactionId"] == name))
        .collect();
    if txs.is_empty() {
        return json!({"error":format!("No transaction named {name} in this run; run_status lists them")});
    }
    let out: Vec<Value> = txs
        .iter()
        .map(|(i, tx)| {
            let id = &tx["transactionId"];
            let start = tx["startMs"].as_f64().unwrap_or(0.0);
            let lines: Vec<String> = events
                .iter()
                .enumerate()
                .filter(|(_, e)| {
                    is_request(e)
                        && if id.is_string() {
                            e["transactionId"] == *id
                        } else {
                            e["transaction"] == tx["name"]
                        }
                })
                .take(200)
                .map(|(j, e)| {
                    let line = crate::results::line(j, e);
                    format!(
                        "#{j} +{:.0}ms {:.1}ms {} {} {} {}{}",
                        e["startMs"].as_f64().map_or(0.0, |s| s - start),
                        e["ms"].as_f64().unwrap_or(0.0),
                        e["status"],
                        line["method"].as_str().unwrap_or(""),
                        short(e["url"].as_str().or(e["name"].as_str()).unwrap_or(""), 200),
                        e["kind"].as_str().unwrap_or(""),
                        e["error"]
                            .as_str()
                            .map(|err| format!(" error: {}", short(err, 200)))
                            .unwrap_or_default()
                    )
                })
                .collect();
            json!({"index":i,"name":tx["name"],"ok":tx["ok"],"ms":tx["ms"],"requests":lines.len(),"lines":lines})
        })
        .collect();
    json!({"transactions":out,"format":"#index +start duration status method url kind [error]; run_event {index} reads one"})
}

/// The log, filtered by level (`error` keeps errors, `warn` errors and warnings) and paged.
pub fn log_page(events: &[Value], args: &Value) -> Value {
    let rank = |l: &str| match l {
        "error" => 0,
        "warn" => 1,
        _ => 2,
    };
    let at_most = rank(args["level"].as_str().unwrap_or("info"));
    let from = args["from"].as_u64().unwrap_or(0) as usize;
    let limit = args["limit"].as_u64().unwrap_or(100).clamp(1, 500) as usize;
    let mut lines = Vec::new();
    let mut next = None;
    let mut bytes = 0;
    for (i, e) in events.iter().enumerate().skip(from) {
        if !is_log(e) || rank(level(e)) > at_most {
            continue;
        }
        let line = log_line(e, 4000);
        if lines.len() == limit || bytes + line.len() > REPORT_BYTES {
            next = Some(i);
            break;
        }
        bytes += line.len();
        lines.push(json!({"index":i,"line":line}));
    }
    json!({"lines":lines,"next":next})
}

/// Studio's validation (its bridge snapshot) as the events of a run: its samples and flow
/// headings in run order, its diagnostics as the engine wrote them (with the flow and
/// transaction they came from), then its log lines. A Studio without `diagnostics` gives only
/// log lines: their script errors are read from them, not attributed to a transaction.
pub fn studio_events(validation: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for item in validation["samples"].as_array().into_iter().flatten() {
        if item.get("type").is_none() && item["flow"].is_string() {
            out.push(json!({"type":"flow","name":item["flow"]}));
        } else {
            out.push(item.clone());
        }
    }
    // The browser console of its browser flows.
    for entry in validation["console"].as_array().into_iter().flatten() {
        if entry["type"] == "browserConsole" {
            out.push(entry.clone());
        }
    }
    // The page stats of its browser transactions and their long frames.
    for (key, kind) in [
        ("stats", "browserStats"),
        ("longFrames", "browserLongFrame"),
    ] {
        for entry in validation[key].as_array().into_iter().flatten() {
            if entry.is_object() {
                let mut event = entry.clone();
                event["type"] = kind.into();
                out.push(event);
            }
        }
    }
    let diagnostics = validation["diagnostics"].as_array();
    // The log lines Studio wrote for those diagnostics, which are not listed twice.
    let mut written = std::collections::HashSet::new();
    for d in diagnostics.into_iter().flatten() {
        if d["type"] == "diagnostic" && d["message"].is_string() {
            written.insert(format!(
                "{}: {}",
                d["name"].as_str().unwrap_or(""),
                d["message"].as_str().unwrap_or("")
            ));
            out.push(d.clone());
        }
    }
    for line in validation["logs"].as_array().into_iter().flatten() {
        let Some(text) = line.as_str() else { continue };
        // `12:00:01.234 [error] TypeScript flow: message`
        let text = match text.split_once(' ') {
            Some((clock, rest)) if clock.len() == 12 && clock.as_bytes()[2] == b':' => rest,
            _ => text,
        };
        let (level, message) = match text.split_once("] ") {
            Some((tag, rest)) if tag.starts_with('[') => (tag[1..].to_ascii_lowercase(), rest),
            _ => ("info".into(), text),
        };
        let level = if level.starts_with("warn") {
            "warn".into()
        } else {
            level
        };
        if level == "error" && written.contains(message) {
            continue;
        }
        // A script error of the flow, as the engine wrote it.
        if level == "error"
            && diagnostics.is_none()
            && let Some(rest) = message.strip_prefix("TypeScript flow: ")
        {
            out.push(json!({"type":"diagnostic","severity":"error","name":"TypeScript flow","message":rest}));
        } else {
            out.push(json!({"type":"log","level":level,"message":message}));
        }
    }
    if let Some(summary) = validation["summary"].as_object() {
        let mut summary = Value::Object(summary.clone());
        summary["type"] = "summary".into();
        out.push(summary);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> Context<'static> {
        Context {
            project: None,
            screenshots: None,
        }
    }
    fn exit(code: i32) -> Option<Exit> {
        Some(Exit::code(code.into()))
    }

    #[test]
    fn a_script_error_with_zero_requests_names_its_line_and_transaction() {
        let dir = bt_test_support::TestDir::new("report-script");
        std::fs::create_dir_all(dir.join("flows")).unwrap();
        std::fs::write(
            dir.join("flows/login.ts"),
            "import { flow } from 'breaktest';\nexport default flow({ name: 'Login' }, async (vu) => {\n  const x: any = undefined;\n  x.foo();\n});\n",
        )
        .unwrap();
        let events = vec![
            json!({"type":"flow","name":"Login"}),
            json!({"type":"sample","kind":"transaction","name":"Sign in","ok":false,"status":0,"ms":0.2,"error":null,"url":null,"transactionId":"t1","flowName":"Login"}),
            json!({"type":"diagnostic","severity":"error","name":"TypeScript flow","message":"TypeError: Cannot read properties of undefined (reading 'foo')\n    at flows/login.ts:4","transactionId":"t1","transaction":"Sign in","flowName":"Login"}),
            json!({"type":"summary","requests":0,"errors":0,"scriptErrors":1}),
        ];
        let context = Context {
            project: Some(&dir),
            screenshots: None,
        };
        let out = report(
            &events,
            "agent",
            "finished",
            exit(1).as_ref(),
            None,
            &context,
        );
        assert_eq!(out["outcome"], "failed");
        assert_eq!(out["counts"]["requests"], 0);
        assert_eq!(out["counts"]["scriptErrors"], 1);
        let error = &out["errors"][0];
        assert_eq!(error["kind"], "script", "{out}");
        assert_eq!(error["transaction"], "Sign in");
        assert_eq!(error["flow"], "Login");
        assert_eq!(
            error["message"],
            "TypeError: Cannot read properties of undefined (reading 'foo')"
        );
        assert_eq!(error["location"]["file"], "flows/login.ts");
        assert_eq!(error["location"]["line"], 4);
        assert_eq!(error["location"]["code"], "x.foo();");
        // Zero requests is a fact, not a guess.
        assert_eq!(out["transactions"][0]["requests"], 0);
        assert!(
            out["log"][0]
                .as_str()
                .unwrap()
                .starts_with("error: TypeScript flow")
        );
    }

    #[test]
    fn a_failed_request_of_the_browser_is_listed_but_fails_nothing() {
        let events = vec![
            json!({"type":"sample","kind":"request","name":"GET /logo.png","ok":false,"status":404,"error":"status 404","resourceType":"image","transaction":"Open","transactionId":"t1","ms":3.0}),
            json!({"type":"sample","kind":"transaction","name":"Open","ok":true,"ms":20.0,"transactionId":"t1"}),
        ];
        let context = Context {
            project: None,
            screenshots: None,
        };
        let out = report(
            &events,
            "agent",
            "finished",
            exit(0).as_ref(),
            None,
            &context,
        );
        assert_eq!(out["outcome"], "passed", "{out}");
        assert_eq!(out["errors"][0]["browser"], true, "{out}");
        assert_eq!(out["counts"]["requestsFailed"], 1);
        // A protocol request that fails still fails it.
        let mut protocol = events.clone();
        protocol[0].as_object_mut().unwrap().remove("resourceType");
        let out = report(
            &protocol,
            "agent",
            "finished",
            exit(0).as_ref(),
            None,
            &context,
        );
        assert_eq!(out["outcome"], "failed", "{out}");
    }

    #[test]
    fn the_browser_console_is_listed_errors_first_and_beside_what_it_explains() {
        let url = "https://api.test/items";
        let mut events = vec![
            json!({"type":"browserConsole","level":"info","source":"console","text":"loaded","transactionId":"t1","transaction":"Open","startMs":1.0}),
            json!({"type":"browserConsole","level":"error","source":"javascript","text":format!("Access to fetch at '{url}' from origin 'https://shop.test' has been blocked by CORS policy: No 'Access-Control-Allow-Origin' header is present on the requested resource."),"url":"https://shop.test/","transactionId":"t1","transaction":"Open","startMs":2.0}),
            json!({"type":"browserConsole","level":"error","source":"network","text":"Failed to load resource: net::ERR_FAILED","url":url,"transactionId":"t1","transaction":"Open","startMs":2.1}),
            json!({"type":"sample","kind":"request","name":"GET api.test/items","ok":false,"status":0,"url":url,"error":"net::ERR_FAILED · CORS: MissingAllowOriginHeader: the response has no Access-Control-Allow-Origin header","resourceType":"fetch","transaction":"Open","transactionId":"t1","ms":3.0}),
            json!({"type":"sample","kind":"transaction","name":"Open","ok":false,"ms":20.0,"transactionId":"t1","protocol":"browser","error":"Timeout 5000ms exceeded.","url":"https://shop.test/"}),
        ];
        for n in 0..40 {
            events.insert(0, json!({"type":"browserConsole","level":"warning","source":"console","text":format!("warning {n} {}", "x".repeat(800)),"startMs":0.5}));
        }
        let context = Context {
            project: None,
            screenshots: None,
        };
        let out = report(
            &events,
            "agent",
            "finished",
            exit(1).as_ref(),
            None,
            &context,
        );
        let console = &out["console"];
        assert_eq!(console["errors"], 2, "{console:#}");
        assert_eq!(console["warnings"], 40);
        assert_eq!(console["entries"][0]["level"], "error");
        assert_eq!(console["entries"][1]["level"], "error");
        assert!(console["entries"][2]["text"].as_str().unwrap().len() < 500);
        assert!(console["more"].as_u64().unwrap() > 0);
        // The request's own lines, and the transaction's errors.
        let errors = out["errors"].as_array().unwrap();
        let request = errors.iter().find(|e| e["kind"] == "request").unwrap();
        assert_eq!(
            request["console"].as_array().unwrap().len(),
            2,
            "{request:#}"
        );
        assert!(
            request["console"][0]["text"]
                .as_str()
                .unwrap()
                .contains("blocked by CORS policy")
        );
        let tx = errors.iter().find(|e| e["kind"] == "transaction").unwrap();
        assert_eq!(tx["console"].as_array().unwrap().len(), 2, "{tx:#}");
        assert!(out.to_string().len() <= REPORT_BYTES);
    }

    #[test]
    fn a_failed_browser_transaction_shows_its_page_and_a_screenshot_file_not_bytes() {
        let dir = bt_test_support::TestDir::new("report-browser");
        let shots = dir.join(".bt/validation");
        let events = vec![
            json!({"type":"sample","kind":"request","name":"GET /login","ok":true,"status":200,"url":"https://shop.test/login","transaction":"Open","transactionId":"t1","ms":3.0}),
            json!({"type":"sample","kind":"transaction","name":"Open","ok":false,"ms":2000.0,"transactionId":"t1","protocol":"browser",
                "error":"Timeout 2000ms exceeded.\nCall log:\n  - waiting for getByLabel('Password')\n","url":"https://shop.test/login",
                "page":{"title":"Access denied","text":"Access denied\nRequest blocked by firewall. Reference #123"},
                "screenshot":{"mimeType":"image/jpeg","width":1280,"height":720,"size":3,"base64":"/9j/"}}),
            json!({"type":"diagnostic","severity":"error","name":"TypeScript flow","message":"TimeoutError: Timeout 2000ms exceeded.\nCall log:\n  - waiting for getByLabel('Password')\n    at flows/br.ts:6","transactionId":"t1"}),
        ];
        let context = Context {
            project: None,
            screenshots: Some(&shots),
        };
        let out = report(
            &events,
            "agent",
            "finished",
            exit(1).as_ref(),
            None,
            &context,
        );
        assert_eq!(out["errors"].as_array().unwrap().len(), 1, "{out}");
        let error = &out["errors"][0];
        assert_eq!(error["kind"], "transaction");
        assert!(
            error["error"]
                .as_str()
                .unwrap()
                .starts_with("Timeout 2000ms")
        );
        assert_eq!(error["location"]["line"], 6);
        assert_eq!(error["page"]["url"], "https://shop.test/login");
        assert_eq!(error["page"]["title"], "Access denied");
        assert!(error["page"]["text"].as_str().unwrap().contains("firewall"));
        let path = error["screenshot"]["path"].as_str().unwrap();
        assert_eq!(std::fs::read(path).unwrap(), vec![0xff, 0xd8, 0xff]);
        assert!(!out.to_string().contains("/9j/"), "no image bytes: {out}");
        assert_eq!(out["transactions"][0]["requests"], 1);
    }

    #[test]
    fn a_failed_request_has_its_exchange_and_the_report_stays_in_budget() {
        let mut events = vec![];
        for i in 0..30 {
            events.push(json!({"type":"sample","kind":"request","name":format!("POST /api/{i}"),"ok":false,"status":403,"ms":12.5,
                "error":"status 403","url":format!("https://shop.test/api/{i}"),
                "requestHeaders":format!("POST /api/{i} HTTP/1.1\nhost: shop.test\ncookie: sid=1\n{}", "x-pad: 1\n".repeat(400)),
                "responseHeaders":"HTTP/1.1 403 Forbidden\ncontent-type: text/html\n",
                "responseBody":format!("<html><title>Forbidden</title>{}</html>", "z".repeat(20_000)),
                "requestBody":"user=demo&password=demo"}));
        }
        for i in 0..200 {
            events.push(json!({"type":"stderr","message":format!("[info] line {i}")}));
        }
        events.push(json!({"type":"stderr","message":"[error] something broke"}));
        let out = report(
            &events,
            "agent",
            "finished",
            exit(1).as_ref(),
            None,
            &none(),
        );
        assert!(
            out.to_string().len() <= REPORT_BYTES,
            "{}",
            out.to_string().len()
        );
        let first = &out["errors"][0];
        assert_eq!(first["kind"], "request");
        assert_eq!(first["method"], "POST");
        assert_eq!(first["status"], 403);
        assert!(
            first["responseBody"]["text"]
                .as_str()
                .unwrap()
                .starts_with("<html><title>Forbidden")
        );
        assert_eq!(first["responseBody"]["more"], true);
        // The fourth failure is a line only; the list says how many more there are.
        assert!(out["errors"][3].get("responseBody").is_none());
        assert_eq!(out["moreErrors"], 10);
        // The error line of the log is never dropped.
        assert!(
            out["log"].to_string().contains("something broke"),
            "{}",
            out["log"]
        );
        assert!(out["moreLog"].as_u64().unwrap() > 0);
    }

    #[test]
    fn a_passed_run_is_compact() {
        let events = vec![
            json!({"type":"sample","kind":"request","name":"GET /","ok":true,"status":200,"transaction":"Home","ms":1.0,"responseBody":"x".repeat(100_000)}),
            json!({"type":"sample","kind":"transaction","name":"Home","ok":true,"ms":1.0}),
            json!({"type":"phase","message":"Checking and compiling the project…"}),
        ];
        let out = report(
            &events,
            "agent",
            "finished",
            exit(0).as_ref(),
            None,
            &none(),
        );
        assert_eq!(out["outcome"], "passed");
        assert!(out.get("errors").is_none());
        assert!(
            out.get("log").is_none(),
            "info lines are left out of a passed run"
        );
        assert_eq!(out["transactions"][0]["requests"], 1);
        assert!(out.to_string().len() < 1500);
    }

    #[test]
    fn the_outcome_follows_the_exit_itself_not_its_text() {
        let events =
            vec![json!({"type":"sample","kind":"transaction","name":"Home","ok":true,"ms":1.0})];
        // What Windows prints for a success, and a text that only looks like one.
        for (text, ok, outcome) in [
            ("exit code: 0", true, "passed"),
            ("exit status: 0", true, "passed"),
            ("cancelled: exit status: 0", false, "failed"),
            ("exit code: 1", false, "failed"),
        ] {
            let exit = Exit {
                text: text.into(),
                ok,
            };
            let out = report(&events, "agent", "finished", Some(&exit), None, &none());
            assert_eq!(out["outcome"], outcome, "{text}");
            assert_eq!(out["exit"], text);
        }
    }

    #[test]
    fn requests_are_counted_per_transaction_by_id_and_by_name_without_one() {
        let mut events = vec![];
        // Two transactions of one name with ids, one without an id, and more than are listed.
        for (id, failed) in [("a", 0), ("b", 2)] {
            for n in 0..3 {
                events.push(json!({"type":"sample","kind":"request","name":"GET /","ok":n >= failed,"status":if n >= failed { 200 } else { 500 },"error":(n < failed).then_some("status 500"),"transaction":"Open","transactionId":id,"ms":1.0}));
            }
            events.push(json!({"type":"sample","kind":"transaction","name":"Open","transactionId":id,"ok":failed == 0,"ms":3.0}));
        }
        events.push(json!({"type":"sample","kind":"request","name":"GET /old","ok":true,"status":200,"transaction":"Old","ms":1.0}));
        events.push(json!({"type":"sample","kind":"transaction","name":"Old","ok":true,"ms":1.0}));
        for n in 0..TRANSACTIONS {
            events.push(json!({"type":"sample","kind":"transaction","name":format!("Empty {n}"),"transactionId":format!("e{n}"),"ok":true,"ms":1.0}));
        }
        let out = report(
            &events,
            "agent",
            "finished",
            exit(1).as_ref(),
            None,
            &none(),
        );
        let lines = out["transactions"].as_array().unwrap();
        assert_eq!(lines.len(), TRANSACTIONS);
        assert_eq!(out["moreTransactions"], 3);
        assert_eq!(
            (&lines[0]["requests"], lines[0].get("requestsFailed")),
            (&json!(3), None)
        );
        assert_eq!(
            (&lines[1]["requests"], &lines[1]["requestsFailed"]),
            (&json!(3), &json!(2))
        );
        assert_eq!(lines[2]["name"], "Old");
        assert_eq!(lines[2]["requests"], 1);
        assert_eq!(lines[3]["requests"], 0);
    }

    fn stats_event(id: &str) -> Value {
        json!({"type":"browserStats","transactionId":id,"transaction":"Checkout","cpu":{"taskMs":355.7,"scriptMs":269.4,"layoutMs":10.9,"styleMs":2.2},
            "layouts":1,"styleRecalcs":3,
            "pages":[{"page":"/checkout","elements":5006,"nodes":10017,"listeners":14,"documents":2,"frames":1,"heapUsed":25737720,"heapTotal":28819456},
                     {"page":"/other","elements":1,"nodes":2,"listeners":3,"documents":1,"frames":1,"heapUsed":1,"heapTotal":2}]})
    }
    fn frame_event(id: Option<&str>, duration: f64, blocking: f64, scripts: Value) -> Value {
        let mut e = json!({"type":"browserLongFrame","page":"/checkout","startMs":10.0,"durationMs":duration,"blockingMs":blocking,"scripts":scripts});
        if let Some(id) = id {
            e["transactionId"] = id.into();
        }
        e
    }
    fn page_events() -> Vec<Value> {
        vec![
            json!({"type":"sample","kind":"transaction","name":"Checkout","ok":true,"ms":400.0,"transactionId":"t1","protocol":"browser"}),
            json!({"type":"sample","kind":"transaction","name":"Plain","ok":true,"ms":5.0,"transactionId":"t2"}),
            stats_event("t1"),
            frame_event(
                Some("t1"),
                120.4,
                70.2,
                json!([{"function":"hydrate","url":"https://shop.test/static/app.js?v=3","durationMs":90.0},{"invoker":"BUTTON#buy.onclick","durationMs":10.0}]),
            ),
            frame_event(
                Some("t1"),
                200.0,
                150.0,
                json!([{"invoker":"Window.requestAnimationFrame","url":"https://shop.test/js/vendor.js","durationMs":30.0},{"function":"small","durationMs":5.0}]),
            ),
            frame_event(Some("t1"), 80.0, 30.0, json!([])),
            // Belongs to no transaction (or one that is not listed): ignored.
            frame_event(None, 900.0, 800.0, json!([])),
            frame_event(Some("gone"), 900.0, 800.0, json!([])),
        ]
    }

    #[test]
    fn a_transaction_with_page_stats_gets_a_compact_page_object() {
        let out = report(
            &page_events(),
            "agent",
            "finished",
            exit(0).as_ref(),
            None,
            &none(),
        );
        let page = &out["transactions"][0]["page"];
        assert_eq!(
            page,
            &json!({"cpuMs":356,"scriptMs":269,"layoutMs":11,"styleMs":2,
                "blockingMs":250,"longFrames":3,
                "worst":{"ms":200,"blockingMs":150,"cause":"Window.requestAnimationFrame · vendor.js"},
                "elements":5006,"nodes":10017,"listeners":14,"heapMb":24.5}),
            "{out:#}"
        );
        // One without either has none.
        assert!(out["transactions"][1].get("page").is_none());
    }

    #[test]
    fn the_cause_of_a_long_frame_is_its_longest_script_in_a_few_words() {
        let frame = |scripts: Value| frame_cause(&json!({"scripts":scripts}));
        assert_eq!(
            frame(
                json!([{"function":"hydrate","url":"https://x.test/a/app.js?v=3#h","durationMs":90},{"function":"other","durationMs":10}])
            ),
            Some("hydrate · app.js".into())
        );
        // Longest wins even when it is not first; the invoker stands in for a missing function.
        assert_eq!(
            frame(json!([{"function":"a","durationMs":1},{"invoker":"IMG.onload","durationMs":9}])),
            Some("IMG.onload".into())
        );
        assert_eq!(frame(json!([{"durationMs":1}])), None);
        assert_eq!(frame(json!([])), None);
        assert_eq!(frame_cause(&json!({})), None);
    }

    #[test]
    fn a_transaction_with_only_long_frames_or_only_stats_leaves_out_what_it_lacks() {
        let mut only_frames = page_events();
        only_frames.retain(|e| e["type"] != "browserStats");
        let out = report(
            &only_frames,
            "agent",
            "finished",
            exit(0).as_ref(),
            None,
            &none(),
        );
        let page = out["transactions"][0]["page"].as_object().unwrap();
        assert!(page.get("cpuMs").is_none() && page.get("nodes").is_none());
        assert_eq!(page["longFrames"], 3);
        let mut only_stats = page_events();
        only_stats.retain(|e| e["type"] != "browserLongFrame");
        let out = report(
            &only_stats,
            "agent",
            "finished",
            exit(0).as_ref(),
            None,
            &none(),
        );
        let page = out["transactions"][0]["page"].as_object().unwrap();
        assert_eq!(page["cpuMs"], 356);
        assert!(page.get("worst").is_none() && page.get("blockingMs").is_none());
        // A frame without scripts has a worst frame without a cause.
        let out = report(
            &[
                json!({"type":"sample","kind":"transaction","name":"T","ok":true,"ms":1.0,"transactionId":"t"}),
                frame_event(Some("t"), 90.0, 40.0, json!([])),
            ],
            "agent",
            "finished",
            exit(0).as_ref(),
            None,
            &none(),
        );
        assert_eq!(
            out["transactions"][0]["page"]["worst"],
            json!({"ms":90,"blockingMs":40})
        );
    }

    #[test]
    fn studios_page_stats_give_the_same_page_object() {
        let events = page_events();
        let validation = json!({
            "samples":[events[0].clone(), events[1].clone()],
            "stats":[stats_event("t1")],
            "longFrames":events[3..].to_vec(),
        });
        let studio = report(
            &studio_events(&validation),
            "studio",
            "finished",
            exit(0).as_ref(),
            None,
            &none(),
        );
        let agent = report(
            &events,
            "studio",
            "finished",
            exit(0).as_ref(),
            None,
            &none(),
        );
        assert_eq!(studio["transactions"], agent["transactions"], "{studio:#}");
        assert!(studio["transactions"][0].get("page").is_some());
        // The events carry their type even when the snapshot's entries do not.
        let mut untyped = validation.clone();
        untyped["stats"][0].as_object_mut().unwrap().remove("type");
        assert!(
            studio_events(&untyped)
                .iter()
                .any(|e| e["type"] == "browserStats")
        );
        // A Studio that sends neither gives no page object.
        let old = json!({"samples":[events[0].clone()]});
        let out = report(
            &studio_events(&old),
            "studio",
            "finished",
            exit(0).as_ref(),
            None,
            &none(),
        );
        assert!(out["transactions"][0].get("page").is_none());
    }

    #[test]
    fn the_report_with_page_stats_for_every_transaction_stays_in_budget() {
        let mut events = vec![];
        for i in 0..TRANSACTIONS {
            let id = format!("t{i}");
            events.push(json!({"type":"sample","kind":"transaction","name":format!("Step {i}"),"ok":true,"ms":400.0,"transactionId":id,"protocol":"browser"}));
            events.push(stats_event(&id));
            for _ in 0..5 {
                events.push(frame_event(
                    Some(&id),
                    120.0,
                    70.0,
                    json!([{"function":"f".repeat(500),"url":format!("https://shop.test/{}.js", "u".repeat(500)),"durationMs":90.0}]),
                ));
            }
        }
        for i in 0..200 {
            events.push(
                json!({"type":"stderr","message":format!("[info] line {i} {}", "x".repeat(200))}),
            );
        }
        let out = report(
            &events,
            "agent",
            "finished",
            exit(0).as_ref(),
            None,
            &none(),
        );
        assert!(
            out.to_string().len() <= REPORT_BYTES,
            "{}",
            out.to_string().len()
        );
        // Trimming starts from the last transaction, so the first keeps its page object, which
        // is small (the cause is cut).
        let page = out["transactions"][0]["page"].to_string();
        assert!(page.len() < 600, "{page}");
        // A report crowded by failed requests loses page objects, then transactions, but fits.
        let mut crowded = events.clone();
        for i in 0..30 {
            crowded.push(json!({"type":"sample","kind":"request","name":format!("GET /{i}"),"ok":false,"status":500,"ms":1.0,"error":"status 500","url":format!("https://shop.test/{i}"),
                "responseBody":"z".repeat(20_000),"requestHeaders":"x-pad: 1\n".repeat(400)}));
        }
        let out = report(
            &crowded,
            "agent",
            "finished",
            exit(1).as_ref(),
            None,
            &none(),
        );
        assert!(
            out.to_string().len() <= REPORT_BYTES,
            "{}",
            out.to_string().len()
        );
    }

    #[test]
    fn studios_snapshot_reads_as_events() {
        let validation = json!({
            "samples":[{"flow":"Login"},
                {"type":"sample","kind":"transaction","name":"Sign in","ok":false,"error":null,"transactionId":"t1","flowName":"Login"},
                {"type":"sample","kind":"transaction","name":"Sign in","ok":false,"error":null,"transactionId":"t2","flowName":"Login"}],
            "diagnostics":[{"type":"diagnostic","severity":"error","name":"TypeScript flow","message":"ReferenceError: user is not defined\n    at flows/login.ts:9","flowName":"Login","transactionId":"t2","transaction":"Sign in"}],
            "logs":["12:00:01.234 [info] Checking and compiling the project…","12:00:01.300 [error] TypeScript flow: ReferenceError: user is not defined\n    at flows/login.ts:9"],
            "summary":{"requests":0,"errors":0,"scriptErrors":1},
        });
        let events = studio_events(&validation);
        let out = report(&events, "studio", "finished", None, None, &none());
        let errors = out["errors"].as_array().unwrap();
        // The first `Sign in` failed without an error of its own; the script error is the second's.
        assert_eq!(errors.len(), 2, "{out}");
        assert_eq!(errors[0]["kind"], "transaction", "{out}");
        assert_eq!(errors[0]["index"], 1);
        assert_eq!(errors[1]["kind"], "script", "{out}");
        assert_eq!(errors[1]["index"], 2);
        assert_eq!(errors[1]["transaction"], "Sign in");
        assert_eq!(errors[1]["flow"], "Login");
        assert_eq!(errors[1]["location"]["line"], 9);
        assert_eq!(
            out["counts"]["scriptErrors"], 1,
            "its log line is not counted again"
        );
        assert_eq!(
            log_page(&events, &json!({"level":"error"}))["lines"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    /// A Studio that sends only log lines: their script error is listed, not attributed.
    #[test]
    fn studios_log_only_snapshot_does_not_guess_the_transaction() {
        let validation = json!({
            "samples":[{"flow":"Login"},{"type":"sample","kind":"transaction","name":"Sign in","ok":false,"error":null}],
            "logs":["12:00:01.300 [error] TypeScript flow: ReferenceError: user is not defined\n    at flows/login.ts:9"],
        });
        let out = report(
            &studio_events(&validation),
            "studio",
            "finished",
            None,
            None,
            &none(),
        );
        let script = out["errors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["kind"] == "script")
            .unwrap();
        assert_eq!(script["transaction"], Value::Null, "{out}");
        assert!(
            script["note"]
                .as_str()
                .unwrap()
                .starts_with("Not attributed"),
            "{out}"
        );
        assert_eq!(script["flow"], "Login");
        assert_eq!(script["location"]["line"], 9);
    }

    fn tx(name: &str, id: &str, flow: &str, ok: bool, start: f64) -> Value {
        json!({"type":"sample","kind":"transaction","name":name,"ok":ok,"error":null,"transactionId":id,"flowName":flow,"startMs":start,"ms":1.0})
    }
    fn script_error(message: &str, id: Option<(&str, &str)>, flow: &str) -> Value {
        let mut d = json!({"type":"diagnostic","severity":"error","name":"TypeScript flow","message":message,"flowName":flow});
        if let Some((id, name)) = id {
            d["transactionId"] = id.into();
            d["transaction"] = name.into();
        }
        d
    }
    fn scripts(out: &Value) -> Vec<Value> {
        out["errors"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "script")
            .cloned()
            .collect()
    }

    #[test]
    fn a_script_error_goes_to_the_transaction_whose_id_it_names() {
        // Two transactions of one name, the second fails: the error is the second's, and the
        // first, which passed, has none.
        let events = vec![
            json!({"type":"flow","name":"A"}),
            tx("Step", "s1", "A", true, 0.0),
            tx("Step", "s2", "A", false, 5.0),
            script_error("Error: second", Some(("s2", "Step")), "A"),
        ];
        let out = report(
            &events,
            "agent",
            "finished",
            exit(1).as_ref(),
            None,
            &none(),
        );
        let s = scripts(&out);
        assert_eq!(s.len(), 1, "{out}");
        assert_eq!(
            (s[0]["index"].as_u64(), &s[0]["transaction"]),
            (Some(2), &json!("Step"))
        );

        // Two flows, each with a failed `Step`, and an error of the first flow's listed after
        // the second's results (flows interleave, parallel branches finish out of order).
        let events = vec![
            json!({"type":"flow","name":"A"}),
            tx("Step", "a1", "A", false, 0.0),
            json!({"type":"flow","name":"B"}),
            tx("Step", "b1", "B", false, 1.0),
            script_error("Error: b", Some(("b1", "Step")), "B"),
            script_error("Error: in a branch", Some(("a1", "Step")), "A"),
        ];
        let out = report(
            &events,
            "agent",
            "finished",
            exit(1).as_ref(),
            None,
            &none(),
        );
        let s = scripts(&out);
        assert_eq!(s.len(), 2, "{out}");
        assert_eq!(
            (s[0]["index"].as_u64(), &s[0]["flow"], &s[0]["message"]),
            (Some(1), &json!("A"), &json!("Error: in a branch"))
        );
        assert_eq!(
            (s[1]["index"].as_u64(), &s[1]["flow"], &s[1]["message"]),
            (Some(3), &json!("B"), &json!("Error: b"))
        );
    }

    #[test]
    fn a_script_error_without_its_transaction_is_not_attributed() {
        // Raised after the last transaction, which failed without an error of its own: not
        // given to it.
        let events = vec![
            tx("Step", "s1", "A", false, 0.0),
            script_error("Error: after the last", None, "A"),
        ];
        let out = report(
            &events,
            "agent",
            "finished",
            exit(1).as_ref(),
            None,
            &none(),
        );
        let s = scripts(&out);
        assert_eq!(s.len(), 1, "{out}");
        assert_eq!(s[0]["index"], 1);
        assert_eq!(s[0]["transaction"], Value::Null);
        assert!(s[0]["note"].as_str().unwrap().contains("outside"), "{out}");
        assert_eq!(out["errors"][0]["kind"], "transaction", "{out}");
        // Naming a transaction whose result is not among the events (trimmed, or a retry's
        // dropped attempt): said so.
        let events = vec![script_error("Error: x", Some(("gone", "Pay")), "A")];
        let out = report(
            &events,
            "agent",
            "finished",
            exit(1).as_ref(),
            None,
            &none(),
        );
        assert!(
            scripts(&out)[0]["note"]
                .as_str()
                .unwrap()
                .contains("transaction Pay"),
            "{out}"
        );
    }

    #[test]
    fn a_failure_inside_a_transaction_is_matched_by_its_id_not_its_name() {
        // The first `Step` failed with a request inside it; the second failed with nothing
        // listed for it, so it is listed itself.
        let events = vec![
            json!({"type":"sample","kind":"request","name":"GET /","ok":false,"status":500,"transaction":"Step","transactionId":"s1","flowName":"A","startMs":0.0}),
            tx("Step", "s1", "A", false, 0.0),
            tx("Step", "s2", "A", false, 5.0),
        ];
        let out = report(
            &events,
            "agent",
            "finished",
            exit(1).as_ref(),
            None,
            &none(),
        );
        let kinds: Vec<(&str, u64)> = out["errors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| (e["kind"].as_str().unwrap(), e["index"].as_u64().unwrap()))
            .collect();
        assert_eq!(kinds, [("request", 0), ("transaction", 2)], "{out}");
    }

    #[test]
    fn a_source_line_is_read_only_from_the_projects_own_sources() {
        let dir = bt_test_support::TestDir::new("report-confine");
        let project = dir.join("project");
        std::fs::create_dir_all(project.join("flows")).unwrap();
        std::fs::create_dir_all(project.join("node_modules/x")).unwrap();
        std::fs::write(
            project.join("flows/a.ts"),
            "one
  two();
",
        )
        .unwrap();
        std::fs::write(
            project.join("node_modules/x/i.js"),
            "dep
",
        )
        .unwrap();
        std::fs::write(
            project.join("notes.txt"),
            "secret
",
        )
        .unwrap();
        std::fs::write(
            dir.join("outside.ts"),
            "secret outside
",
        )
        .unwrap();
        std::fs::write(
            project.join("big.ts"),
            "x
"
            .repeat(SOURCE_BYTES as usize),
        )
        .unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("outside.ts"), project.join("flows/link.ts"))
                .unwrap();
            std::os::unix::fs::symlink(&dir, project.join("up")).unwrap();
        }
        let context = Context {
            project: Some(&project),
            screenshots: None,
        };
        let code = |file: &str, line: u64| location(&context, file, line).get("code").cloned();
        assert_eq!(code("flows/a.ts", 2), Some(json!("two();")));
        let outside = dir.join("outside.ts").to_string_lossy().into_owned();
        for (file, line) in [
            (outside.as_str(), 1),
            ("../outside.ts", 1),
            ("flows/../../outside.ts", 1),
            ("./flows/a.ts", 2),
            ("flows/link.ts", 1),
            ("up/outside.ts", 1),
            ("notes.txt", 1),
            ("node_modules/x/i.js", 1),
            ("big.ts", 1),
            ("flows/a.ts", 0),
            ("flows\\a.ts", 2),
            ("missing.ts", 1),
        ] {
            let at = location(&context, file, line);
            assert!(at.get("code").is_none(), "{file}: {at}");
            // The place is still given, as text.
            assert_eq!(at["line"], line, "{file}");
            assert!(at["file"].is_string(), "{file}");
        }
        // Without a project nothing is read.
        assert!(location(&none(), "flows/a.ts", 2).get("code").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_screenshot_is_not_written_through_a_symlink_out_of_the_project() {
        let dir = bt_test_support::TestDir::new("report-shot-link");
        let project = dir.join("project");
        let elsewhere = dir.join("elsewhere");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, project.join(".bt")).unwrap();
        let shots = project.join(".bt/validation");
        let context = Context {
            project: Some(&project),
            screenshots: Some(&shots),
        };
        let out = screenshot(
            &context,
            3,
            &json!({"mimeType":"image/png","width":1,"height":1,"base64":"/9j/"}),
        );
        assert!(out.get("path").is_none(), "{out}");
        assert!(!elsewhere.join("validation/3.png").exists());
    }

    #[test]
    fn base64_decodes() {
        assert_eq!(base64("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64("/9j/").unwrap(), vec![0xff, 0xd8, 0xff]);
    }
}

//! The input data of a browser validation ([`super::Validation`]) as proposals in the list of
//! correlations, labelled `Input data`: where a request sends the value of a profile variable
//! or of a column of a data-file row, it becomes `${name}`; a data-file read becomes a `csv`
//! step at the start of its transaction; a secret's token becomes `vu.secret(name)`.
//!
//! A value is replaced only where it stands as it is, with no letter or digit right before or
//! after it. Short values and plain words (`true`, a four-digit pin) are listed but off unless
//! switched on; a secret is always replaced. A value that is both input data and found by a
//! correlation is input data.
use super::plan::Transaction;
use super::{Entry, Har, Input};
use crate::correlate::{Exchange, Proposal};
use bt_plan::ts_syntax::quote;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

/// Values shorter than this are off by default.
const MIN_LENGTH: usize = 4;
/// Numbers shorter than this are off by default.
const MIN_NUMBER_LENGTH: usize = 6;
/// The `csv()` options a data-file read keeps.
const CSV_OPTIONS: [&str; 8] = [
    "header",
    "quoted",
    "order",
    "seed",
    "variables",
    "delimiter",
    "sharing",
    "onEnd",
];

/// Whether a value is distinct enough to replace without looking.
fn distinct(value: &str) -> bool {
    let value = value.trim();
    let number = value
        .bytes()
        .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-');
    value.chars().count()
        >= if number {
            MIN_NUMBER_LENGTH
        } else {
            MIN_LENGTH
        }
        && !matches!(
            value.to_ascii_lowercase().as_str(),
            "true" | "false" | "null" | "undefined"
        )
}

/// Whether `text` holds `value` with no letter or digit right before or after it.
fn holds(text: &str, value: &str) -> bool {
    let alone = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    text.match_indices(value).any(|(at, _)| {
        alone(text[..at].chars().last()) && alone(text[at + value.len()..].chars().next())
    })
}

/// What a request sends, as the importer writes it, with base64 header values decoded
/// (`Basic` credentials and the like) and the messages a socket sent, binary ones as bytes. An
/// `exact` value (a secret's token) counts wherever it is, also in the names of the events an
/// event stream's flow waits for.
fn sends(exchange: &Exchange, entry: &Entry, value: &str, exact: bool) -> bool {
    let found = |text: &str| {
        if exact {
            text.contains(value)
        } else {
            holds(text, value)
        }
    };
    exchange.request.iter().any(|(_, text)| found(text))
        || entry.headers.iter().any(|(_, header)| {
            crate::correlate::basic_header(header)
                .map(|(_, credentials)| credentials)
                .or_else(|| crate::correlate::base64_text(header))
                .is_some_and(|decoded| found(&decoded))
        })
        || entry
            .websocket
            .iter()
            .flat_map(|messages| messages.iter())
            .filter(|m| m["type"] == "send")
            .any(|m| {
                let data = m["data"].as_str().unwrap_or("");
                if m["opcode"] != 2 {
                    return found(data);
                }
                let bytes = super::base64_decode(data).unwrap_or_default();
                if exact {
                    bytes.windows(value.len()).any(|w| w == value.as_bytes())
                } else {
                    String::from_utf8(bytes).is_ok_and(|text| found(&text))
                }
            })
        // An event stream's event names: the flow waits for each by its name. A secret's token
        // there is read with `vu.secret`.
        || exact
            && entry
                .sse
                .iter()
                .flat_map(|events| events.iter())
                .any(|e| found(e["event"].as_str().unwrap_or("")))
}

/// The `csv` step of a data-file read, or why there is none.
fn csv_step(file: &str, options: &serde_json::Map<String, Value>) -> Result<Value, String> {
    let mut csv = serde_json::Map::new();
    csv.insert("file".into(), json!(file));
    let unknown: Vec<&String> = options
        .keys()
        .filter(|k| !CSV_OPTIONS.contains(&k.as_str()))
        .collect();
    if !unknown.is_empty() {
        return Err(format!(
            "its options {} are not `csv()` options",
            unknown
                .iter()
                .map(|k| format!("`{k}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    csv.extend(options.clone());
    serde_json::from_value::<bt_plan::model::Csv>(Value::Object(csv.clone()))
        .map_err(|e| format!("its options do not read: {e}"))?;
    Ok(json!({ "csv": csv }))
}

/// The transaction a data-file read goes in: the one it names, else the first that starts at
/// its time or later, else the last.
fn read_transaction(id: &str, at_ms: Option<f64>, transactions: &[Transaction]) -> Option<usize> {
    let start = |t: &Transaction| {
        t.before
            .iter()
            .chain(&t.entries)
            .chain(&t.after)
            .map(|e| e.start_ms)
            .fold(f64::INFINITY, f64::min)
    };
    (!id.is_empty())
        .then(|| transactions.iter().position(|t| t.id == id))
        .flatten()
        .or_else(|| at_ms.and_then(|at| transactions.iter().position(|t| start(t) >= at)))
        .or_else(|| transactions.len().checked_sub(1))
}

/// When a row was read: its time, else when its transaction started.
fn read_at(at_ms: Option<f64>, transaction: &Transaction) -> f64 {
    at_ms.unwrap_or_else(|| {
        transaction
            .before
            .iter()
            .chain(&transaction.entries)
            .chain(&transaction.after)
            .map(|e| e.start_ms)
            .fold(f64::INFINITY, f64::min)
    })
}

/// Each input of the validation that can be replaced: its proposal id, label, variable and
/// where it may be replaced (all requests, or those after a data-file read).
struct Candidate {
    id: String,
    name: String,
    kind: &'static str,
    variable: String,
    value: String,
    label: String,
    /// When the row was read, and when the next row of the same file was: the requests that
    /// started in between send it.
    scope: Option<(f64, Option<f64>)>,
}

fn candidates(har: &Har, transactions: &[Transaction]) -> Vec<Candidate> {
    let Some(validation) = &har.validation else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for input in &validation.inputs {
        if let Input::Secret { name, token } = input
            && bt_plan::template::is_name(&format!("{}{name}", bt_codegen::SECRET_PREFIX))
        {
            out.push(Candidate {
                id: format!("input-secret:{name}"),
                name: format!("secret `{name}`"),
                kind: "secret",
                variable: name.clone(),
                value: token.clone(),
                label: "secrets".into(),
                scope: None,
            });
        }
    }
    let reads: Vec<(usize, &String, Option<f64>)> = validation
        .inputs
        .iter()
        .enumerate()
        .filter_map(|(number, input)| match input {
            Input::Data {
                file,
                options,
                transaction_id,
                at_ms,
                ..
            } if csv_step(file, options).is_ok() => Some((
                number,
                file,
                read_transaction(transaction_id, *at_ms, transactions)
                    .map(|at| read_at(*at_ms, &transactions[at])),
            )),
            _ => None,
        })
        .collect();
    for (position, (number, file, at)) in reads.iter().enumerate() {
        let Input::Data { values, .. } = &validation.inputs[*number] else {
            continue;
        };
        let Some(at) = *at else { continue };
        let next = reads[position + 1..]
            .iter()
            .find(|(_, other, _)| other == file)
            .and_then(|(_, _, at)| *at);
        for (column, value) in values {
            if bt_plan::template::is_name(column) && !value.is_empty() {
                out.push(Candidate {
                    id: format!("input-data:{}:{column}", position + 1),
                    name: format!("column `{column}` of {file}"),
                    kind: "data",
                    variable: column.clone(),
                    value: value.clone(),
                    label: (*file).clone(),
                    scope: Some((at, next)),
                });
            }
        }
    }
    for input in &validation.inputs {
        if let Input::Variables { values } = input {
            for (name, value) in values {
                if bt_plan::template::is_name(name)
                    && !value.is_empty()
                    && !out
                        .iter()
                        .any(|c| c.kind == "variables" && c.variable == *name)
                {
                    out.push(Candidate {
                        id: format!("input-variables:{name}"),
                        name: format!("profile variable `{name}`"),
                        kind: "variables",
                        variable: name.clone(),
                        value: value.clone(),
                        label: "profile variables".into(),
                        scope: None,
                    });
                }
            }
        }
    }
    out
}

/// The input data as proposals over the kept requests (`exchanges` are theirs, in order): the
/// secrets, the columns of each data-file read, then the profile variables. Only values some
/// request sends are proposed.
pub(super) fn proposals(
    har: &Har,
    kept: &[&Entry],
    transactions: &[Transaction],
    exchanges: &[Exchange],
) -> Vec<Proposal> {
    candidates(har, transactions)
        .into_iter()
        .filter_map(|candidate| {
            let targets: Vec<usize> = kept
                .iter()
                .enumerate()
                .filter(|(_, entry)| {
                    candidate.scope.is_none_or(|(read, next)| {
                        entry.start_ms >= read && next.is_none_or(|next| entry.start_ms < next)
                    })
                })
                .filter(|(position, entry)| {
                    sends(
                        &exchanges[*position],
                        entry,
                        &candidate.value,
                        candidate.kind == "secret",
                    )
                })
                .map(|(position, _)| position)
                .collect();
            let first = *targets.first()?;
            Some(Proposal {
                id: candidate.id,
                rule: "input".into(),
                group: "Input data".into(),
                name: candidate.name,
                variable: candidate.variable,
                enabled: candidate.kind == "secret" || distinct(&candidate.value),
                value: candidate.value,
                source: first,
                source_label: candidate.label,
                target_labels: targets
                    .iter()
                    .map(|&t| exchanges[t].label.clone())
                    .collect(),
                targets,
                generic: false,
                extract: Value::Null,
                input: Some(candidate.kind),
            })
        })
        .collect()
}

/// A plan template of text and variables as TypeScript, and whether it is text only; none for
/// a template with functions.
fn expression(template: &str) -> Option<(String, bool)> {
    use bt_plan::template::Segment;
    let segments = bt_plan::template::parse(template).ok()?;
    let mut parts = Vec::new();
    for segment in &segments {
        match segment {
            Segment::Text(text) => parts.push(quote(text)),
            Segment::Variable(name) => parts.push(read(name)),
            _ => return None,
        }
    }
    let literal = segments.iter().all(|s| matches!(s, Segment::Text(_)));
    Some(match parts.len() {
        0 => (quote(""), true),
        _ => (parts.join(" + "), literal),
    })
}

/// A cookie's value, a plan template, as TypeScript, and whether it is the recorded value as
/// it is: variables and secrets are read; a template with functions is the recorded value with
/// its secrets and chosen variables read.
pub(super) fn cookie_value(template: &str, recorded: &str, chosen: &[&Proposal]) -> (String, bool) {
    expression(template).unwrap_or_else(|| (payload(recorded, chosen), true))
}

/// A variable or a secret as TypeScript.
fn read(name: &str) -> String {
    bt_codegen::secret_expression(name).unwrap_or_else(|| {
        if bt_plan::ts_syntax::is_identifier(name) {
            format!("vu.vars.{name}")
        } else {
            format!("vu.vars[{}]", quote(name))
        }
    })
}

/// `cookies.set({ name, value, domain, path, secure? });`, `value` being TypeScript, or
/// `cookies.delete({ name, domain, path });` for a cookie the page removed.
pub(super) fn cookie_call(cookie: &super::ScriptCookie, value: &str) -> String {
    if cookie.removed {
        return format!(
            "cookies.delete({{ name: {}, domain: {}, path: {} }});",
            quote(&cookie.name),
            quote(&cookie.domain),
            quote(&cookie.path)
        );
    }
    let secure = if cookie.secure { ", secure: true" } else { "" };
    format!(
        "cookies.set({{ name: {}, value: {value}, domain: {}, path: {}{secure} }});",
        quote(&cookie.name),
        quote(&cookie.domain),
        quote(&cookie.path)
    )
}

/// The text of a WebSocket message as TypeScript: secrets and the chosen profile variables
/// read where the message holds them as they are (data-file columns stay as recorded).
pub(super) fn payload(text: &str, chosen: &[&Proposal]) -> String {
    let applied = crate::correlate::Applied {
        inputs: BTreeMap::from([(
            0,
            chosen
                .iter()
                .filter(|p| matches!(p.input, Some("secret" | "variables")))
                .flat_map(|p| replaced(p))
                .collect(),
        )]),
        ..Default::default()
    };
    let escaped = text.replace("${", "$${");
    let template = applied.substitute(0, &escaped, crate::correlate::Context::Raw);
    if template == escaped {
        return quote(text);
    }
    expression(&template).map_or_else(|| quote(text), |(code, _)| code)
}

/// A field of a socket step as TypeScript: every text with its secrets and chosen profile
/// variables read; bytes as a `Uint8Array`, a secret in them encoded where it was.
pub(super) fn stream_field(key: &str, value: &Value, chosen: &[&Proposal]) -> String {
    match value {
        Value::Array(items) if matches!(key, "payload" | "body") => {
            let bytes: Vec<u8> = items
                .iter()
                .filter_map(|b| b.as_u64().map(|b| b as u8))
                .collect();
            // Each token of a chosen secret, with the TypeScript that reads the secret encoded so.
            // Each token of a chosen secret, with the TypeScript that reads the secret encoded so.
            let secrets: Vec<(&str, &str)> = chosen
                .iter()
                .filter(|p| p.input == Some("secret"))
                .map(|p| (p.value.as_str(), p.variable.as_str()))
                .collect();
            let mut parts = Vec::new();
            let (mut start, mut i) = (0, 0);
            while i < bytes.len() {
                let found = secrets.iter().find_map(|(base, name)| {
                    let rest = bytes[i..].strip_prefix(base.as_bytes())?;
                    let end = rest.windows(2).position(|w| w == b"__")?;
                    let kind = std::str::from_utf8(&rest[..end]).ok()?;
                    Some((
                        base.len() + end + 2,
                        read(&bt_codegen::secret_variable(kind, name)),
                    ))
                });
                match found {
                    Some((length, secret)) => {
                        parts.push(format!("...{}", list(&bytes[start..i])));
                        parts.push(format!("...new TextEncoder().encode({secret})"));
                        i += length;
                        start = i;
                    }
                    None => i += 1,
                }
            }
            if parts.is_empty() {
                return format!("new Uint8Array({value})");
            }
            parts.push(format!("...{}", list(&bytes[start..])));
            format!("Uint8Array.from([{}])", parts.join(", "))
        }
        Value::String(text) => payload(text, chosen),
        Value::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(|item| stream_field("", item, chosen))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Object(map) => format!(
            "{{ {} }}",
            map.iter()
                .map(|(k, v)| format!("{}: {}", quote(k), stream_field("", v, chosen)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => other.to_string(),
    }
}

/// Bytes as a list, as JSON writes it.
fn list(bytes: &[u8]) -> String {
    format!(
        "[{}]",
        bytes
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(",")
    )
}

/// Makes sure no secret's token is left in the plan: a text gets the secret's variable (encoded
/// as the token says), a script reads it with `vu.secret` (scripts hold tokens only inside a
/// string), a step's name names the secret. A request whose base64 text holds a token (a
/// binary body) is marked with a TODO. Each such place is a note; the converter puts every
/// token where it belongs itself, so none should be left.
pub(super) fn no_tokens(
    har: &Har,
    plan: &mut Value,
    files: &[(String, Vec<u8>)],
    notes: &mut Vec<String>,
) {
    let secrets: Vec<(&str, &str)> = har
        .validation
        .iter()
        .flat_map(|v| &v.inputs)
        .filter_map(|input| match input {
            Input::Secret { name, token } => Some((token.as_str(), name.as_str())),
            _ => None,
        })
        .collect();
    if secrets.is_empty() {
        return;
    }
    /// Where a text is: a template, a script, or the name of a step (shown in the results,
    /// so it never gets the secret's value: it names the secret instead).
    #[derive(Clone, Copy, PartialEq)]
    enum Place {
        Template,
        Script,
        Name,
    }
    fn walk(value: &mut Value, place: Place, secrets: &[(&str, &str)], found: &mut Vec<String>) {
        match value {
            Value::String(text) => {
                for (base, name) in secrets {
                    if !text.contains(base) {
                        continue;
                    }
                    let tokens: Vec<(String, String)> = crate::correlate::secret_tokens(text, base)
                        .into_iter()
                        .map(|(token, kind)| (token.to_owned(), kind.to_owned()))
                        .collect();
                    for (token, kind) in tokens {
                        let variable = bt_codegen::secret_variable(&kind, name);
                        let with = match place {
                            Place::Name => format!("{{secret {name}}}"),
                            Place::Script => format!("\" + {} + \"", read(&variable)),
                            Place::Template if bt_plan::template::is_name(&variable) => {
                                format!("${{{variable}}}")
                            }
                            Place::Template => String::new(),
                        };
                        *text = text.replace(&token, &with);
                    }
                    // What is left of a token, cut or of no known kind, is removed.
                    *text = text.replace(base, "");
                    if place != Place::Name {
                        found.push((*name).to_owned());
                    }
                }
            }
            Value::Array(items) => items
                .iter_mut()
                .for_each(|i| walk(i, place, secrets, found)),
            Value::Object(map) => {
                let step = map.contains_key("steps")
                    || map.contains_key("method")
                    || map.contains_key("path")
                    || map.contains_key("url");
                for (key, item) in map.iter_mut() {
                    let inner = match key.as_str() {
                        "inline" => Place::Script,
                        "name" if step && item.is_string() => Place::Name,
                        _ => place,
                    };
                    walk(item, inner, secrets, found);
                }
            }
            _ => {}
        }
    }
    /// Whether a text of `value` is base64 of bytes that hold a token.
    fn encoded(value: &Value, secrets: &[(&str, &str)]) -> Option<String> {
        match value {
            Value::String(text) => {
                let bytes = super::base64_decode(text)?;
                secrets
                    .iter()
                    .find(|(base, _)| bytes.windows(base.len()).any(|w| w == base.as_bytes()))
                    .map(|(_, name)| (*name).to_owned())
            }
            Value::Array(items) => items.iter().find_map(|i| encoded(i, secrets)),
            Value::Object(map) => map.values().find_map(|v| encoded(v, secrets)),
            _ => None,
        }
    }
    /// Requests holding an encoded token, each in a group whose name is a TODO comment.
    fn mark(
        value: &mut Value,
        files: &[(String, Vec<u8>)],
        secrets: &[(&str, &str)],
        marked: &mut Vec<String>,
    ) {
        match value {
            Value::Array(items) => {
                for item in items.iter_mut() {
                    if let Some(name) = item.get("request").and_then(|r| {
                        if let Some(path) = r.pointer("/body/file").and_then(Value::as_str)
                            && let Some((_, bytes)) = files.iter().find(|(file, _)| file == path)
                            && let Some((_, name)) = secrets.iter().find(|(base, _)| {
                                bytes.windows(base.len()).any(|w| w == base.as_bytes())
                            })
                        {
                            return Some((*name).to_owned());
                        }
                        encoded(r, secrets)
                    }) {
                        let step = item.take();
                        *item = json!({ "group": {
                            "name": format!("TODO(bt import): this request's body holds the secret `{name}` in bytes it sends as recorded; it sends a placeholder there until the body is built with vu.secret(\"{name}\")"),
                            "steps": [step],
                        }});
                        marked.push(name);
                    } else {
                        mark(item, files, secrets, marked);
                    }
                }
            }
            Value::Object(map) => map
                .values_mut()
                .for_each(|v| mark(v, files, secrets, marked)),
            _ => {}
        }
    }
    let mut marked = Vec::new();
    mark(plan, files, &secrets, &mut marked);
    marked.sort();
    marked.dedup();
    if !marked.is_empty() {
        notes.push(format!("TODO: {} request(s) send the secret(s) {} inside a binary body; the body sends a placeholder there, so rebuild it with `vu.secret`", marked.len(), marked.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")));
    }
    let mut found = Vec::new();
    walk(plan, Place::Template, &secrets, &mut found);
    debug_assert!(
        found.is_empty(),
        "secret tokens left in the plan: {found:?}"
    );
    found.sort();
    found.dedup();
    if !found.is_empty() {
        notes.push(format!("TODO: the secret(s) {} were left in a place the import does not write a secret in; they are read with `vu.secret` there, or left out where a variable cannot be written: check the flow", found.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")));
    }
}

/// Leaves out the correlations of a value that is input data.
pub(super) fn prefer(inputs: &[&Proposal], correlations: &mut Vec<Proposal>) {
    correlations.retain(|c| !inputs.iter().any(|i| i.value == c.value.trim()));
}

/// What stands for an input in recorded text, with its template and whether it is exact: each
/// token of a secret (one per way the browser encoded it) with the secret encoded the same way,
/// the value of other input data with its variable.
fn replaced(proposal: &Proposal) -> Vec<(String, String, bool)> {
    match proposal.input {
        // The token base: `Applied::substitute` reads each token's kind where it is.
        Some("secret") => vec![(
            proposal.value.clone(),
            format!(
                "${{{}}}",
                bt_codegen::secret_variable("raw", &proposal.variable)
            ),
            true,
        )],
        _ => vec![(
            proposal.value.clone(),
            format!("${{{}}}", proposal.variable),
            false,
        )],
    }
}

/// The chosen input data by the position of the requests that send it.
pub(super) fn substitutions(chosen: &[&Proposal]) -> BTreeMap<usize, Vec<(String, String, bool)>> {
    let mut out: BTreeMap<usize, Vec<(String, String, bool)>> = BTreeMap::new();
    for proposal in chosen {
        for &target in &proposal.targets {
            out.entry(target).or_default().extend(replaced(proposal));
        }
    }
    out
}

/// The `csv` steps of the data-file reads with a chosen column, by transaction, each with
/// when it was read: it goes before the first wave with a request that started then or later.
pub(super) fn reads(
    har: &Har,
    transactions: &[Transaction],
    chosen: &[&Proposal],
) -> HashMap<usize, Vec<(f64, Value)>> {
    let mut out: HashMap<usize, Vec<(f64, Value)>> = HashMap::new();
    let Some(validation) = &har.validation else {
        return out;
    };
    let mut position = 0;
    for input in &validation.inputs {
        let Input::Data {
            file,
            options,
            transaction_id,
            at_ms,
            ..
        } = input
        else {
            continue;
        };
        let Ok(step) = csv_step(file, options) else {
            continue;
        };
        position += 1;
        let prefix = format!("input-data:{position}:");
        if chosen.iter().any(|p| p.id.starts_with(&prefix))
            && let Some(at) = read_transaction(transaction_id, *at_ms, transactions)
        {
            let when = read_at(*at_ms, &transactions[at]);
            out.entry(at).or_default().push((when, step));
        }
    }
    out
}

/// What the import report says about the input data: what was replaced, what is off, and
/// what no request sends.
pub(super) fn notes(
    har: &Har,
    proposals: &[Proposal],
    chosen: &[&Proposal],
    notes: &mut Vec<String>,
) {
    let Some(validation) = &har.validation else {
        return;
    };
    let quoted = |list: Vec<String>| list.join(", ");
    if !chosen.is_empty() {
        notes.push(format!(
            "input data replaced by variables: {}",
            quoted(chosen.iter().map(|p| p.name.clone()).collect())
        ));
    }
    let secrets: Vec<String> = chosen
        .iter()
        .filter(|p| p.input == Some("secret"))
        .map(|p| format!("`{}`", p.variable))
        .collect();
    if !secrets.is_empty() {
        notes.push(format!("the flow reads the secret(s) {} with `vu.secret`; the project declares them in `secrets` and gets their values at run time, as for the browser flow", secrets.join(", ")));
    }
    let off: Vec<String> = proposals
        .iter()
        .filter(|p| p.input.is_some() && !chosen.iter().any(|c| c.id == p.id))
        .map(|p| p.name.clone())
        .collect();
    if !off.is_empty() {
        notes.push(format!("input data left as recorded (short values match by accident; switch them on in the import wizard): {}", quoted(off)));
    }
    let mut missing = Vec::new();
    let mut unusable = Vec::new();
    let mut position = 0;
    let proposed = |id: &str| proposals.iter().any(|p| p.id == id);
    for input in &validation.inputs {
        match input {
            Input::Variables { values } => {
                for (name, value) in values {
                    if !bt_plan::template::is_name(name) {
                        unusable.push(format!("profile variable `{name}` (not a variable name)"));
                    } else if !value.is_empty() && !proposed(&format!("input-variables:{name}")) {
                        missing.push(format!("profile variable `{name}`"));
                    }
                }
            }
            Input::Data {
                file,
                options,
                values,
                ..
            } => match csv_step(file, options) {
                Err(why) => unusable.push(format!("the row read from {file} ({why})")),
                Ok(_) => {
                    position += 1;
                    for (column, value) in values {
                        if !bt_plan::template::is_name(column) {
                            unusable
                                .push(format!("column `{column}` of {file} (not a variable name)"));
                        } else if !value.is_empty()
                            && !proposed(&format!("input-data:{position}:{column}"))
                        {
                            missing.push(format!("column `{column}` of {file}"));
                        }
                    }
                }
            },
            Input::Secret { name, .. } => {
                if !bt_plan::template::is_name(&format!("{}{name}", bt_codegen::SECRET_PREFIX)) {
                    unusable.push(format!("secret `{name}` (its name cannot be written in a request; the requests send a placeholder instead of it, write `vu.secret(\"{name}\")` there)"));
                } else if !proposed(&format!("input-secret:{name}")) {
                    missing.push(format!("secret `{name}`"));
                }
            }
        }
    }
    missing.dedup();
    if !missing.is_empty() {
        notes.push(format!("input data no request sends as it is, so left out (the page may use it only in the browser, or send it changed): {}", quoted(missing)));
    }
    if !unusable.is_empty() {
        notes.push(format!(
            "input data that cannot be replaced: {}",
            quoted(unusable)
        ));
    }
}

//! Correlation of a BreakTest archive's recording: the archive keeps each sampler's recorded
//! response, so the predefined correlation rules of HAR import apply to the converted plan.
//! A value a rule finds in a response gets an `extract` on that request, and later requests
//! that send it use the variable. Generic candidates are not applied here.

use crate::correlate::{self, Context, Exchange};
use crate::jmx::Recorded;
use crate::report::Report;
use serde_json::{Map, Value};
use std::collections::HashMap;

/// Key a converted request carries its recording's exchange id under until correlation.
pub(super) const EXCHANGE: &str = "__breaktestExchange";

/// Every string a request sends, with how the plan writes it; `visit` may replace it.
fn texts(request: &mut Map<String, Value>, visit: &mut dyn FnMut(Context, &mut String)) {
    fn walk(value: &mut Value, context: Context, visit: &mut dyn FnMut(Context, &mut String)) {
        match value {
            Value::String(text) => visit(context, text),
            Value::Array(items) => items.iter_mut().for_each(|item| walk(item, context, visit)),
            Value::Object(map) => map.values_mut().for_each(|item| walk(item, context, visit)),
            _ => {}
        }
    }
    for (key, value) in request.iter_mut() {
        match key.as_str() {
            "path" | "url" | "headers" => walk(value, Context::Raw, visit),
            "query" => walk(value, Context::Decoded, visit),
            "body" => match value {
                Value::Object(body) => {
                    for (kind, inner) in body.iter_mut() {
                        match kind.as_str() {
                            "form" => walk(inner, Context::Decoded, visit),
                            "multipart" => {
                                if let Some(fields) = inner.get_mut("fields") {
                                    walk(fields, Context::Decoded, visit);
                                }
                            }
                            "json" => walk(inner, Context::Raw, visit),
                            _ => {}
                        }
                    }
                }
                other => walk(other, Context::Raw, visit),
            },
            _ => {}
        }
    }
}

/// Gives the requests with a recording their ids, applies the correlation rules to `plan`
/// using the recorded responses unless `propose` is false, and takes the exchange ids out of
/// the requests again.
pub(super) fn recorded(
    plan: &mut Value,
    recordings: &HashMap<String, Recorded>,
    report: &mut Report,
    recording_links: &mut Vec<(String, usize)>,
    namespace: &str,
    propose: bool,
) {
    let mut requests = Vec::new();
    super::request::requests(plan, &mut requests);
    let ids: Vec<Option<String>> = requests
        .iter_mut()
        .map(|r| {
            r.remove(EXCHANGE)
                .and_then(|v| v.as_str().map(str::to_owned))
        })
        .collect();
    if recordings.is_empty() || ids.iter().all(Option::is_none) {
        return;
    }
    for (request, id) in requests.iter_mut().zip(&ids) {
        if let Some(recorded) = id.as_ref().and_then(|id| recordings.get(id)) {
            let id = super::recording_id(namespace, recording_links.len());
            request.insert("id".into(), id.clone().into());
            recording_links.push((id, recorded.history_index));
        }
    }
    if !propose {
        return;
    }
    let exchanges: Vec<Exchange> = requests
        .iter_mut()
        .zip(&ids)
        .map(|(request, id)| {
            let mut sent = Vec::new();
            texts(request, &mut |context, text| {
                sent.push((context, text.clone()))
            });
            let recorded = id.as_ref().and_then(|id| recordings.get(id));
            let method = request
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("GET");
            let place = request
                .get("path")
                .or(request.get("url"))
                .and_then(Value::as_str)
                .unwrap_or("");
            Exchange {
                request: sent,
                response_headers: recorded.map(|r| r.headers.clone()).unwrap_or_default(),
                response_body: recorded.and_then(|r| r.body.clone()).filter(|_| {
                    let content_type = recorded
                        .and_then(|r| {
                            r.headers
                                .iter()
                                .find(|(n, _)| n.eq_ignore_ascii_case("content-type"))
                        })
                        .map(|(_, v)| v.as_str())
                        .unwrap_or("");
                    correlate::scannable(content_type)
                }),
                label: format!("{method} {}", place.split('?').next().unwrap_or(place)),
            }
        })
        .collect();
    let proposals = correlate::propose(&exchanges, &correlate::builtin_rules());
    let applied = correlate::apply(&proposals, &correlate::Choice::default());
    for (source, extracts) in &applied.extracts {
        let request = &mut requests[*source];
        let extract = request
            .entry("extract")
            .or_insert_with(|| Value::Object(Map::new()));
        if let Value::Object(map) = extract {
            for (variable, extractor) in extracts {
                map.entry(variable.clone())
                    .or_insert_with(|| extractor.clone());
            }
        }
    }
    for (target, request) in requests.iter_mut().enumerate() {
        if applied.replacements.contains_key(&target) {
            texts(request, &mut |context, text| {
                *text = applied.substitute(target, text, context)
            });
        }
    }
    for correlation in &applied.correlations {
        let source = &exchanges[correlation.source].label;
        report.correlations.push(format!(
            "`{}` ({}): taken from `{source}`, sent by {} later request(s)",
            correlation.variable,
            correlation.name,
            correlation.targets.len()
        ));
    }
}

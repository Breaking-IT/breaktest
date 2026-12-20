//! A NeoLoad project as a BreakTest JMX: User Paths become thread groups, containers
//! transactions, pages their requests (the resources after the first in parallel), and shared
//! containers controllers outside the thread groups that module controllers call.

use super::{Note, Options, Project, basename, tree::N};
use crate::Error;
use std::collections::{BTreeMap, BTreeSet};

fn element(tag: &str, gui: &str, name: &str, on: bool) -> N {
    N::new(tag)
        .with("guiclass", gui)
        .with("testclass", tag)
        .with("testname", name)
        .with("enabled", on)
}

/// Adds an element and the hash tree of its children.
fn pair(tree: &mut N, n: N, children: N) {
    tree.children.push(n);
    tree.children.push(children);
}

fn empty() -> N {
    N::new("hashTree")
}

fn property(kind: &str, name: &str, text: impl ToString) -> N {
    N::new(kind).with("name", name).txt(text)
}

fn enabled(n: &N) -> bool {
    !["false", "0", "no", "disabled"]
        .contains(&n.a("enabled", "true").trim().to_lowercase().as_str())
}

fn num(n: &N, key: &str) -> i64 {
    n.a(key, "0").trim().parse().unwrap_or(0)
}

/// Seconds in NeoLoad (`1.5`) as milliseconds.
fn seconds_ms(n: &N, key: &str) -> i64 {
    (n.a(key, "0").trim().parse::<f64>().unwrap_or(0.0) * 1000.0).round() as i64
}

/// The request headers that are not the client's own business: the length, cookies and host
/// are the engine's; HTTP/2 pseudo-headers are not headers. `zstd` is dropped from
/// Accept-Encoding, which the engine does not decode.
fn headers(n: &N) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for h in n.all("header") {
        let name = h.a("name", "");
        if ["content-length", "cookie", "host"].contains(&name.to_lowercase().as_str())
            || name.starts_with(':')
            || name.is_empty()
        {
            continue;
        }
        let value = clean_header(name, h.a("value", ""));
        match out.iter_mut().find(|(k, _)| k == name) {
            Some((_, v)) => *v = value,
            None => out.push((name.into(), value)),
        }
    }
    out
}

fn clean_header(name: &str, value: &str) -> String {
    if !name.eq_ignore_ascii_case("accept-encoding") {
        return value.into();
    }
    value
        .split(',')
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && !s
                    .split(';')
                    .next()
                    .unwrap_or("")
                    .trim()
                    .eq_ignore_ascii_case("zstd")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The headers every request of a User Path sends alike.
fn common(actions: &[&N]) -> Vec<(String, String)> {
    let Some(first) = actions.first() else {
        return vec![];
    };
    let mut out = headers(first);
    for a in &actions[1..] {
        let h = headers(a);
        out.retain(|v| h.contains(v));
    }
    out
}

fn header_manager(headers: &[(String, String)], name: &str) -> N {
    let mut n = element("HeaderManager", "HeaderPanel", name, true);
    let mut list = property("collectionProp", "HeaderManager.headers", "");
    for (k, v) in headers {
        let mut e = N::new("elementProp")
            .with("name", "")
            .with("elementType", "Header");
        e.prop("stringProp", "Header.name", k);
        e.prop("stringProp", "Header.value", v);
        list.children.push(e);
    }
    n.children.push(list);
    n
}

/// A parameter's name or value as sent: NeoLoad keeps it encoded unless its flag says the
/// value is to be encoded when sent.
fn logical(p: &N, key: &str, flag: &str) -> String {
    let v = p.a(key, "");
    if p.a(flag, "true") == "false" {
        crate::percent::decode_component(v)
    } else {
        v.into()
    }
}

/// Percent-encodes a query value, leaving `${variables}` as they are.
fn encoded(v: &str) -> String {
    let mut out = String::new();
    let mut i = 0;
    let b = v.as_bytes();
    while i < b.len() {
        if b[i..].starts_with(b"${")
            && let Some(end) = b[i..].iter().position(|b| *b == b'}')
        {
            out.push_str(&v[i..i + end + 1]);
            i += end + 1;
            continue;
        }
        let c = b[i];
        if c.is_ascii_alphanumeric() || b"_.-~".contains(&c) {
            out.push(c as char);
        } else {
            out.push_str(&format!("%{c:02X}"));
        }
        i += 1;
    }
    out
}

fn query_string(params: Vec<&N>) -> String {
    params
        .into_iter()
        .map(|p| {
            format!(
                "{}{}{}",
                encoded(&logical(p, "name", "encodeName")),
                p.a("separator", "="),
                encoded(&logical(p, "value", "encodeValue"))
            )
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// The property that names the NeoLoad request (its uid) whose recording a sampler has.
pub(super) const RECORDING: &str = "BreakTest.recording.exchangeId";

/// Whether NeoLoad kept what was sent and received for the request `a`.
pub(super) fn recorded(a: &N) -> bool {
    !a.a("uid", "").is_empty()
        && [
            "requestContentFileDescription",
            "responsePageFileDescription",
            "responseHeaders",
        ]
        .iter()
        .any(|tag| a.child(tag).is_some_and(|n| !n.text.trim().is_empty()))
}

/// The body the project holds for the request `a`, as text or as bytes.
pub(super) fn request_body(a: &N) -> Option<Vec<u8>> {
    match a.child("textPostContent").filter(|n| !n.text.is_empty()) {
        Some(n) => Some(n.text.clone().into_bytes()),
        None => recorded_body(a),
    }
}

/// A request's body as text; a body that is not text is a file, see [`binary_body`].
fn raw_body(n: &N) -> Option<String> {
    if let Some(n) = n.child("textPostContent").filter(|n| !n.text.is_empty()) {
        return Some(n.text.clone());
    }
    recorded_body(n).and_then(|bytes| String::from_utf8(bytes).ok())
}

fn recorded_body(n: &N) -> Option<Vec<u8>> {
    use base64::Engine;
    let encoded = n.child("binaryPostContentBase64")?;
    base64::engine::general_purpose::STANDARD
        .decode(encoded.text.split_whitespace().collect::<String>())
        .ok()
}

/// A body that is not UTF-8 text (an uploaded document, an image): sent from a file of the
/// project, by the name [`body_file`] gives it.
pub(super) fn binary_body(n: &N) -> Option<Vec<u8>> {
    if n.child("textPostContent")
        .is_some_and(|n| !n.text.is_empty())
    {
        return None;
    }
    recorded_body(n).filter(|bytes| std::str::from_utf8(bytes).is_err())
}

pub(super) fn body_file(n: &N) -> String {
    format!("neoload-body-{}.bin", n.a("uid", "request"))
}

/// A request's label: its path with `${x}` as `{x}`, so a variable does not run in a name.
pub(super) fn label(path: &str) -> String {
    use std::sync::LazyLock;
    static VARIABLE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\$\{([^}]*)\}").expect("pattern"));
    VARIABLE
        .replace_all(if path.is_empty() { "/" } else { path }, "{$1}")
        .into_owned()
}

/// The scenario's and a User Path's think time policy.
#[derive(Clone)]
struct Think {
    /// 0 as recorded, 1 none, 2 the fixed `value`.
    policy: String,
    value: i64,
    /// A random spread of ± `range` percent.
    range: Option<i64>,
}

#[derive(Clone)]
struct Ctx {
    common: Vec<(String, String)>,
    enabled: bool,
    think: Think,
    /// Shared containers by uid, to their unique name.
    fragments: BTreeMap<String, String>,
    /// The User Path and containers down to here, for notes.
    path: Vec<String>,
}

impl Ctx {
    /// What is not converted.
    fn note(&self, notes: &mut Vec<Note>, n: &N, reason: impl Into<String>) {
        self.push(notes, n, reason.into(), false);
    }

    /// What is converted but needs a look.
    fn review(&self, notes: &mut Vec<Note>, n: &N, reason: impl Into<String>) {
        self.push(notes, n, reason.into(), true);
    }

    fn push(&self, notes: &mut Vec<Note>, n: &N, reason: String, review: bool) {
        let mut path = self.path.clone();
        path.push(n.a("name", n.a("uid", "")).to_owned());
        notes.push(Note {
            element: format!("neoload:{}", n.tag),
            path: path.join(" / "),
            reason,
            review,
        });
    }

    fn inside(&self, n: &N, on: bool) -> Ctx {
        let mut next = self.clone();
        next.enabled = on;
        next.path.push(n.a("name", n.a("uid", "")).to_owned());
        next
    }
}

fn think(p: &Project, vu: Option<&N>) -> Think {
    let runtime = p.runtime.as_ref();
    let policy = vu.and_then(|v| v.child("thinktime-policy"));
    Think {
        policy: runtime
            .map(|n| n.a("thinktimePolicy", "0"))
            .unwrap_or("0")
            .into(),
        value: runtime.map(|n| num(n, "thinktimeValue")).unwrap_or(0),
        range: policy
            .filter(|n| n.a("thinkTimeMode", "") == "MODE_RANGE_THINK_TIME")
            .map(|n| num(n, "thinktimeRangeValue"))
            .filter(|range| *range > 0),
    }
}

/// The pause after a page, as (least, random extra) milliseconds.
fn delay(think: &Think, recorded: i64) -> (i64, i64) {
    let base = match think.policy.as_str() {
        "1" => 0,
        "2" => think.value,
        _ => recorded,
    };
    match think.range {
        Some(range) if base > 0 => (
            (base as f64 * (1. - range as f64 / 100.)).max(0.) as i64,
            (base as f64 * range as f64 / 100. * 2.).max(0.) as i64,
        ),
        _ => (base.max(0), 0),
    }
}

fn pause(tree: &mut N, delay: i64, range: i64, comment: &str, on: bool) {
    if delay <= 0 && range <= 0 {
        return;
    }
    let mut n = element("TestAction", "TestActionGui", "Think Time", on);
    n.prop("intProp", "ActionProcessor.action", 1);
    n.prop("intProp", "ActionProcessor.target", 0);
    n.prop("stringProp", "ActionProcessor.duration", 0);
    if !comment.is_empty() {
        n.prop("stringProp", "TestPlan.comments", comment);
    }
    let t = if range > 0 {
        let mut t = element(
            "UniformRandomTimer",
            "UniformRandomTimerGui",
            "Uniform Random Timer",
            on,
        );
        t.prop("stringProp", "ConstantTimer.delay", delay.max(0));
        t.prop("stringProp", "RandomTimer.range", range);
        t
    } else {
        let mut t = element("ConstantTimer", "ConstantTimerGui", "Constant Timer", on);
        t.prop("stringProp", "ConstantTimer.delay", delay);
        t
    };
    let mut kids = empty();
    pair(&mut kids, t, empty());
    pair(tree, n, kids);
}

/// A Flow Control Action that ends something: 0 the user, 3 the iteration.
fn stop(tree: &mut N, n: &N, action: i64, on: bool) {
    let mut e = element("TestAction", "TestActionGui", n.a("name", "Stop"), on);
    e.prop("intProp", "ActionProcessor.action", action);
    e.prop("intProp", "ActionProcessor.target", 0);
    e.prop("stringProp", "ActionProcessor.duration", 0);
    pair(tree, e, empty());
}

/// A NeoLoad operator as the BreakTest JMX's structured condition has it.
fn operator(raw: &str) -> (String, bool) {
    let known = |s: &str| (s.to_owned(), true);
    match raw.trim().to_uppercase().as_str() {
        "EQUALS" | "EQUAL" => known("equals"),
        "DIFFERENT" | "DIFFERENT_FROM" | "NOT_EQUALS" | "NOT_EQUAL" => known("not_equals"),
        "CONTAINS" => known("contains"),
        "NOT_CONTAINS" | "DOES_NOT_CONTAIN" => known("not_contains"),
        "STARTS_WITH" => known("starts_with"),
        "NOT_STARTS_WITH" | "DOES_NOT_START_WITH" => known("not_starts_with"),
        "ENDS_WITH" => known("ends_with"),
        "NOT_ENDS_WITH" | "DOES_NOT_END_WITH" => known("not_ends_with"),
        "MATCH_REGEXP" | "MATCHREGEXP" | "MATCHES_REGEXP" | "MATCHES" | "MATCH" | "REGEXP" => {
            known("matches_regex")
        }
        "NOT_MATCH_REGEXP" | "NOT_MATCHREGEXP" | "NOT_MATCHES_REGEXP" | "NOT_MATCHES"
        | "NOT_MATCH" => known("not_matches_regex"),
        "GREATER" | "GREATER_THAN" => known("greater_than"),
        "GREATER_EQUAL" | "GREATER_OR_EQUAL" | "GREATER_THAN_OR_EQUAL" | "GREATER_EQUALS" => {
            known("greater_than_or_equal")
        }
        "LESS" | "LESS_THAN" | "LESSER" | "LESSER_THAN" | "LOWER" | "LOWER_THAN" => {
            known("less_than")
        }
        "LESS_EQUAL"
        | "LESS_OR_EQUAL"
        | "LESS_THAN_OR_EQUAL"
        | "LESSER_EQUAL"
        | "LESSER_OR_EQUAL"
        | "LESSER_THAN_OR_EQUAL"
        | "LOWER_EQUAL"
        | "LOWER_OR_EQUAL" => known("less_than_or_equal"),
        "EXISTS" | "IS_DEFINED" | "DEFINED" => known("exists"),
        "NOT_EXISTS" | "IS_NOT_DEFINED" | "NOT_DEFINED" | "UNDEFINED" => known("not_exists"),
        other => (other.to_lowercase(), false),
    }
}

/// A switch case as a condition: the value equals the case, or (the default) none of them.
fn switch_condition(controller: &mut N, value: &str, cases: &[&str], default: bool) {
    controller.prop("stringProp", "IfController.condition", "");
    controller.prop("stringProp", "IfController.conditionMatch", "all");
    let mut list = property("collectionProp", "IfController.conditions", "");
    for case in cases {
        let mut e = N::new("elementProp")
            .with("name", "")
            .with("elementType", "IfControllerCondition");
        e.prop("stringProp", "IfController.condition.operand1", value);
        e.prop(
            "stringProp",
            "IfController.condition.operator",
            if default { "not_equals" } else { "equals" },
        );
        e.prop("stringProp", "IfController.condition.operand2", case);
        list.children.push(e);
    }
    controller.children.push(list);
    controller.prop("boolProp", "IfController.evaluateAll", false);
    controller.prop("boolProp", "IfController.useExpression", true);
}

/// The opposite operator, for the else branch.
fn negated(op: &str) -> String {
    match op {
        "equals" => "not_equals".into(),
        "not_equals" => "equals".into(),
        "greater_than" => "less_than_or_equal".into(),
        "greater_than_or_equal" => "less_than".into(),
        "less_than" => "greater_than_or_equal".into(),
        "less_than_or_equal" => "greater_than".into(),
        "exists" => "not_exists".into(),
        "not_exists" => "exists".into(),
        other => match other.strip_prefix("not_") {
            Some(positive) => positive.into(),
            None => format!("not_{other}"),
        },
    }
}

/// Sets the structured conditions of an If or While controller (`prefix`); `negate` writes
/// the opposite, for an else branch. An empty condition (`""` equals `""`) is true, as in
/// NeoLoad; a while loop on it would run forever, so it is noted.
fn conditions(
    controller: &mut N,
    prefix: &str,
    n: &N,
    negate: bool,
    ctx: &Ctx,
    notes: &mut Vec<Note>,
) {
    let source = n.child("conditions");
    let rows: Vec<&N> = source
        .map(|c| {
            c.all("condition")
                .filter(|c| !(c.a("operand1", "").is_empty() && c.a("operand2", "").is_empty()))
                .collect()
        })
        .unwrap_or_default();
    // NeoLoad's match type 1 is "any"; the default is "all".
    let mut any = source.is_some_and(|c| c.a("match-type", "") == "1");
    if rows.is_empty() {
        // Always true: an else branch never runs, a then branch always does.
        controller.prop(
            "stringProp",
            &format!("{prefix}.condition"),
            if negate { "false" } else { "true" },
        );
        if !negate && prefix == "WhileController" {
            ctx.review(notes, n, "the condition is empty, so it is always true and the loop runs until the iteration ends; give it a condition");
        }
        return;
    }
    // not (a and b) is (not a) or (not b).
    if negate {
        any = !any;
    }
    controller.prop("stringProp", &format!("{prefix}.condition"), "");
    controller.prop(
        "stringProp",
        &format!("{prefix}.conditionMatch"),
        if any { "any" } else { "all" },
    );
    let mut list = property("collectionProp", &format!("{prefix}.conditions"), "");
    for c in rows {
        let (mut op, known) = operator(c.a("operator", "EQUALS"));
        if !known {
            ctx.review(
                notes,
                n,
                format!(
                    "the operator `{}` is not known; check the condition",
                    c.a("operator", "")
                ),
            );
        }
        if negate {
            op = negated(&op);
        }
        let mut e = N::new("elementProp")
            .with("name", "")
            .with("elementType", format!("{prefix}Condition"));
        e.prop(
            "stringProp",
            &format!("{prefix}.condition.operand1"),
            c.a("operand1", ""),
        );
        e.prop("stringProp", &format!("{prefix}.condition.operator"), op);
        e.prop(
            "stringProp",
            &format!("{prefix}.condition.operand2"),
            c.a("operand2", ""),
        );
        list.children.push(e);
    }
    controller.children.push(list);
}

/// Whether a page under these elements loads resources in parallel.
fn has_parallel(p: &Project, items: Vec<&N>, depth: usize) -> bool {
    if depth > 64 {
        return false;
    }
    items.into_iter().any(|n| {
        n.tag == "http-page" && p.pages(n).len() > 2
            || n.children
                .iter()
                .filter(|n| matches!(n.tag.as_str(), "then-container" | "else-container"))
                .any(|n| has_parallel(p, p.refs(n), depth + 1))
            || p.refs(n)
                .into_iter()
                .any(|n| has_parallel(p, vec![n], depth + 1))
    })
}

/// A container as a transaction. With parallel resources the transaction takes its wall time,
/// else the sum of its requests, as NeoLoad reports it.
fn transaction(p: &Project, n: &N, on: bool) -> N {
    let mut out = element(
        "TransactionController",
        "TransactionControllerGui",
        n.a("name", "Transaction"),
        on,
    );
    out.prop("boolProp", "TransactionController.includeTimers", false);
    out.prop("boolProp", "TransactionController.parent", true);
    out.prop(
        "stringProp",
        "TransactionController.timingMode",
        if has_parallel(p, p.refs(n), 0) {
            "total_include_timers"
        } else {
            "sum_child_samples"
        },
    );
    out
}

/// Whether a pattern finds its match in the recorded headers rather than the body.
fn in_headers(p: &Project, n: &N, pattern: &str) -> bool {
    let Ok(rx) = regex::Regex::new(pattern) else {
        return false;
    };
    if pattern.is_empty() {
        return false;
    }
    let in_body = n
        .child("responsePageFileDescription")
        .and_then(|n| p.files.text(n.text.trim()))
        .is_some_and(|s| rx.is_match(&s));
    !in_body
        && n.child("responseHeaders")
            .is_some_and(|n| !n.text.is_empty() && rx.is_match(&n.text))
}

/// The recorded status, when it was an error: the request does not fail on it, as it did not
/// when recorded.
fn recorded_error(a: &N) -> Option<i64> {
    use std::sync::LazyLock;
    static STATUS: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^HTTP/\S+\s+(\d{3})\b").expect("pattern"));
    a.a("recordedResponseCode", "")
        .parse::<i64>()
        .ok()
        .or_else(|| {
            a.child("responseHeaders").and_then(|n| {
                STATUS
                    .captures(n.text.trim_start())
                    .and_then(|c| c[1].parse().ok())
            })
        })
        .filter(|n| (400..=599).contains(n))
}

fn assertions(tree: &mut N, p: &Project, a: &N, ctx: &Ctx, notes: &mut Vec<Note>) {
    if let Some(code) = recorded_error(a) {
        let mut n = element(
            "ResponseAssertion",
            "AssertionGui",
            &format!("Ignore HTTP-{code}"),
            true,
        );
        // JMeter's own spelling of the property.
        n.prop("collectionProp", "Asserion.test_strings", "");
        n.prop(
            "stringProp",
            "TestPlan.comments",
            format!("Recorded HTTP-{code} response, ignoring it"),
        );
        n.prop("stringProp", "Assertion.custom_message", "");
        n.prop(
            "stringProp",
            "Assertion.test_field",
            "Assertion.response_code",
        );
        n.prop("boolProp", "Assertion.assume_success", true);
        n.prop("intProp", "Assertion.test_type", 16);
        pair(tree, n, empty());
    }
    let Some(list) = a.child("assertions") else {
        return;
    };
    for assertion in &list.children {
        // JMeter's test type: 1 matches, 2 contains, 4 not.
        let (pattern, name, mut kind) = match assertion.tag.as_str() {
            // A plugin request's content assertion reads its body as the plain one does.
            "assertion-content" | "assertion-plugin-content"
                if assertion.a("byXPath", "false") != "true" =>
            {
                (
                    assertion.a("pattern", ""),
                    assertion.a("name", "Content Assertion"),
                    2,
                )
            }
            "assertion-response" => (
                assertion
                    .child("testString")
                    .map(|n| n.text.as_str())
                    .unwrap_or(""),
                assertion.a("name", "Response Assertion"),
                if assertion.a("matchType", "false") == "true" {
                    1
                } else {
                    2
                },
            ),
            _ => {
                ctx.note(notes, assertion, "this kind of assertion is not converted");
                continue;
            }
        };
        if assertion.a("notType", "false") == "true" {
            kind |= 4;
        }
        let mut n = element("ResponseAssertion", "AssertionGui", name, true);
        let mut strings = property("collectionProp", "Asserion.test_strings", "");
        strings.prop("stringProp", "0", pattern);
        n.children.push(strings);
        n.prop("stringProp", "Assertion.custom_message", "");
        n.prop(
            "stringProp",
            "Assertion.test_field",
            if in_headers(p, a, pattern) {
                "Assertion.response_headers"
            } else {
                "Assertion.response_data"
            },
        );
        n.prop("boolProp", "Assertion.assume_success", false);
        n.prop("intProp", "Assertion.test_type", kind);
        pair(tree, n, empty());
    }
}

/// A NeoLoad variable extractor: a regular expression on the body or the headers (the simple
/// mode, text before and after, is the expression it stands for), or a JSONPath. NeoLoad can
/// narrow the response with an XPath or JSONPath before its expression; the expression alone
/// then reads the whole body, which is noted.
fn extractors(tree: &mut N, a: &N, ctx: &Ctx, notes: &mut Vec<Note>) {
    for ve in a.all("variable-extractor") {
        let name = ve.a("name", "");
        let mut regex = ve.a("regExp", "").to_owned();
        if regex.is_empty() {
            let (start, end) = (ve.a("startsWithSimple", ""), ve.a("endsWithSimple", ""));
            if !start.is_empty() || !end.is_empty() {
                regex = format!("{}(.*?){}", regex::escape(start), regex::escape(end));
            }
        }
        if !ve.a("extractFromVarNameSimple", "").is_empty()
            || !ve.a("extractFromVarNameAdv", "").is_empty()
        {
            ctx.review(notes, ve, format!("`{name}` is extracted from a variable, not the response; check the converted extractor"));
        }
        // NeoLoad's default only counts when it is set.
        let default = if ve.a("setDefaultValue", "true") == "false" {
            ""
        } else {
            ve.a("defaultValue", "")
        };
        let whole = matches!(regex.as_str(), "" | "(.*)" | "(.+)" | "(.*?)");
        let jsonpath = ve.a("jsonpath", "");
        if ve.a("extractType", "0") == "4" && !jsonpath.is_empty() {
            if whole {
                let mut x = element(
                    "JSONPostProcessor",
                    "JSONPostProcessorGui",
                    &format!("Extract {name}"),
                    true,
                );
                for (k, v) in [
                    ("referenceNames", name),
                    ("jsonPathExprs", jsonpath),
                    ("match_numbers", ve.a("matchNumber", "1")),
                    ("defaultValues", default),
                ] {
                    x.prop("stringProp", &format!("JSONPostProcessor.{k}"), v);
                }
                pair(tree, x, empty());
                continue;
            }
            ctx.review(notes, ve, format!("NeoLoad took `{name}` from the JSONPath `{jsonpath}` and then the expression; the expression reads the whole body"));
        }
        let xpath = ve.a("xpath", "");
        if ve.a("extractType", "0") == "3" && !xpath.is_empty() {
            if whole {
                ctx.note(
                    notes,
                    ve,
                    format!("the XPath extractor for `{name}` (`{xpath}`) is not converted"),
                );
                continue;
            }
            ctx.review(notes, ve, format!("NeoLoad took `{name}` from the XPath `{xpath}` and then the expression; the expression reads the whole body"));
        }
        if regex.is_empty() {
            ctx.note(
                notes,
                ve,
                format!("the extractor for `{name}` has no expression"),
            );
            continue;
        }
        let headers = match ve.a("extractType", "0") {
            "1" => "true",
            "2" | "5" => {
                // Two extractors of one variable would overwrite each other's match.
                ctx.review(notes, ve, format!("NeoLoad searched the headers and the body for `{name}`; the body is searched"));
                "false"
            }
            _ => "false",
        };
        let mut x = element(
            "RegexExtractor",
            "RegexExtractorGui",
            &format!("Extract {name}"),
            true,
        );
        for (k, v) in [
            ("useHeaders", headers),
            ("refname", name),
            ("regex", regex.as_str()),
            ("template", ve.a("template", "$1$")),
            ("default", default),
            ("match_number", ve.a("matchNumber", "1")),
        ] {
            x.prop("stringProp", &format!("RegexExtractor.{k}"), v);
        }
        pair(tree, x, empty());
    }
}

/// A multipart body, when the request has one: its text fields, and the parts NeoLoad
/// recorded or uploads, as files.
fn multipart(n: &mut N, a: &N) -> bool {
    let Some(parts) = a.child("multiparts").filter(|m| !m.children.is_empty()) else {
        return false;
    };
    let mut arguments = N::new("elementProp")
        .with("name", "HTTPsampler.Arguments")
        .with("elementType", "Arguments");
    let mut list = property("collectionProp", "Arguments.arguments", "");
    let mut files = N::new("elementProp")
        .with("name", "HTTPsampler.Files")
        .with("elementType", "HTTPFileArgs");
    let mut uploads = property("collectionProp", "HTTPFileArgs.files", "");
    for part in &parts.children {
        let name = part.a("name", "");
        if part.tag == "multipart-string" {
            let mut arg = N::new("elementProp")
                .with("name", name)
                .with("elementType", "HTTPArgument");
            // A multipart field is sent as it is; marked encoded, any value is a field.
            arg.prop("boolProp", "HTTPArgument.always_encode", true);
            arg.prop("stringProp", "Argument.value", part.a("value", ""));
            arg.prop("stringProp", "Argument.metadata", "=");
            arg.prop("boolProp", "HTTPArgument.use_equals", true);
            arg.prop("stringProp", "Argument.name", name);
            list.children.push(arg);
        } else {
            let path = part.a("attachedFilename", part.a("filename", ""));
            let mut file = N::new("elementProp")
                .with("name", path)
                .with("elementType", "HTTPFileArg");
            file.prop("stringProp", "File.path", basename(path));
            file.prop("stringProp", "File.paramname", name);
            file.prop("stringProp", "File.mimetype", part.a("contentType", ""));
            uploads.children.push(file);
        }
    }
    arguments.children.push(list);
    files.children.push(uploads);
    n.children.push(arguments);
    n.children.push(files);
    true
}

fn sampler(tree: &mut N, p: &Project, a: &N, ctx: &Ctx, on: bool, notes: &mut Vec<Note>) {
    let server = p.servers.get(a.a("serverUid", ""));
    let attr = |k: &str, d: &str| server.map(|n| n.a(k, d)).unwrap_or(d).to_owned();
    if server.is_none() {
        ctx.review(
            notes,
            a,
            format!(
                "the server `{}` is not in the project; set the request's host",
                a.a("serverUid", "")
            ),
        );
    }
    let protocol = if attr("ssl", "false") == "true" {
        "https"
    } else {
        "http"
    };
    let mut port = attr("port", "");
    if protocol == "https" && port == "443" || protocol == "http" && port == "80" {
        port.clear();
    }
    let path = a.a("path", "/");
    let mut full = path.to_owned();
    let query = query_string(a.all("urlPostParameter").collect());
    if !query.is_empty() {
        full.push(if full.contains('?') { '&' } else { '?' });
        full.push_str(&query);
    }
    let mut n = element("HTTPSamplerProxy", "HttpTestSampleGui", &label(path), on);
    // What NeoLoad recorded for the request becomes its recording (`neoload::recordings`).
    if recorded(a) {
        n.prop("stringProp", RECORDING, a.a("uid", ""));
    }
    let args: Vec<&N> = a.all("parameter").collect();
    let raw = raw_body(a);
    let parts = multipart(&mut n, a);
    let mut arguments = N::new("elementProp")
        .with("name", "HTTPsampler.Arguments")
        .with("elementType", "Arguments");
    let mut list = property("collectionProp", "Arguments.arguments", "");
    let binary = !parts && args.is_empty() && binary_body(a).is_some();
    if parts {
        // The parts are the body.
    } else if binary {
        let mut files = N::new("elementProp")
            .with("name", "HTTPsampler.Files")
            .with("elementType", "HTTPFileArgs");
        let mut list = property("collectionProp", "HTTPFileArgs.files", "");
        let mut file = N::new("elementProp")
            .with("name", body_file(a))
            .with("elementType", "HTTPFileArg");
        file.prop("stringProp", "File.path", body_file(a));
        file.prop("stringProp", "File.paramname", "");
        let content_type = a
            .all("header")
            .find(|h| h.a("name", "").eq_ignore_ascii_case("content-type"))
            .map(|h| h.a("value", ""))
            .unwrap_or("");
        file.prop("stringProp", "File.mimetype", content_type);
        list.children.push(file);
        files.children.push(list);
        n.children.push(files);
    } else if args.is_empty()
        && let Some(raw) = raw
    {
        n.prop("boolProp", "HTTPSampler.postBodyRaw", true);
        let mut arg = N::new("elementProp")
            .with("name", "")
            .with("elementType", "HTTPArgument");
        arg.prop("boolProp", "HTTPArgument.always_encode", false);
        arg.prop("stringProp", "Argument.value", raw);
        arg.prop("stringProp", "Argument.metadata", "=");
        list.children.push(arg);
    } else {
        arguments = arguments
            .with("guiclass", "HTTPArgumentsPanel")
            .with("testclass", "Arguments")
            .with("testname", "User Defined Variables")
            .with("enabled", "true");
        for a in args {
            let name = logical(a, "name", "encodeName");
            let mut arg = N::new("elementProp")
                .with("name", &name)
                .with("elementType", "HTTPArgument");
            arg.prop("boolProp", "HTTPArgument.always_encode", true);
            arg.prop(
                "stringProp",
                "Argument.value",
                logical(a, "value", "encodeValue"),
            );
            arg.prop("stringProp", "Argument.metadata", a.a("separator", "="));
            arg.prop("boolProp", "HTTPArgument.use_equals", true);
            arg.prop("stringProp", "Argument.name", name);
            list.children.push(arg);
        }
    }
    if !parts {
        arguments.children.push(list);
        n.children.push(arguments);
    }
    for (k, v) in [
        ("domain", attr("hostname", "")),
        ("port", port),
        ("protocol", protocol.into()),
        ("contentEncoding", "".into()),
        ("path", full),
        ("method", a.a("method", "GET").into()),
    ] {
        n.prop("stringProp", &format!("HTTPSampler.{k}"), v);
    }
    let close = a.all("header").any(|h| {
        h.a("name", "").eq_ignore_ascii_case("connection")
            && h.a("value", "").trim().eq_ignore_ascii_case("close")
    });
    for (k, v) in [
        (
            "follow_redirects",
            a.a("followRedirects", "false") == "true",
        ),
        ("auto_redirects", false),
        ("use_keepalive", !close),
        ("DO_MULTIPART_POST", parts),
    ] {
        n.prop("boolProp", &format!("HTTPSampler.{k}"), v);
    }
    let mut kids = empty();
    let own: Vec<_> = headers(a)
        .into_iter()
        .filter(|(k, _)| !ctx.common.iter().any(|(c, _)| c.eq_ignore_ascii_case(k)))
        .collect();
    if !own.is_empty() {
        pair(
            &mut kids,
            header_manager(&own, "HTTP Header Manager"),
            empty(),
        );
    }
    extractors(&mut kids, a, ctx, notes);
    assertions(&mut kids, p, a, ctx, notes);
    pair(tree, n, kids);
}

/// The NeoLoad script API in a JavaScript action, as the JMeter script API that the
/// TypeScript import's translation starts from.
pub(super) fn translate_script(raw: &str) -> String {
    let c = r"context\s*\.\s*";
    let vu = format!("{c}currentVU\\s*\\.\\s*");
    let fail_with = regex::Regex::new(&format!(r"{c}fail\s*\(\s*([^,()]+?)\s*,\s*([^()]+?)\s*\)"))
        .expect("pattern");
    let mut out = fail_with
        .replace_all(raw, |m: &regex::Captures| {
            format!(
                "SampleResult.setResponseCode({}); SampleResult.setResponseMessage({}); SampleResult.setSuccessful(false)",
                m[1].trim(),
                m[2].trim()
            )
        })
        .into_owned();
    let fail = regex::Regex::new(&format!(r"{c}fail\s*\(([^()]*)\)")).expect("pattern");
    out = fail
        .replace_all(&out, |m: &regex::Captures| {
            if m[1].trim().is_empty() {
                "SampleResult.setSuccessful(false)".into()
            } else {
                format!(
                    "SampleResult.setSuccessful(false); SampleResult.setResponseMessage({})",
                    m[1].trim()
                )
            }
        })
        .into_owned();
    let substitutions: [(String, &str); 15] = [
        (
            format!(r"{c}variableManager\s*\.\s*getValue\s*\("),
            "vars.get(",
        ),
        (
            format!(r"{c}variableManager\s*\.\s*setValue\s*\("),
            "vars.put(",
        ),
        (
            format!(r"{c}stopTest\s*\([^()]*\)"),
            "ctx.getEngine().stopTest(false)",
        ),
        (
            format!(r"{vu}getCurrentIteration\s*\(\s*\)"),
            "vars.getIteration()",
        ),
        (
            format!(r"{vu}getPopulationName\s*\(\s*\)"),
            "ctx.getThreadGroup().getName()",
        ),
        (format!(r"{vu}get\s*\("), "vars.getObject("),
        (format!(r"{vu}put\s*\("), "vars.putObject("),
        (format!(r"{vu}remove\s*\("), "vars.remove("),
        (format!(r"{vu}stop\s*\(\s*\)"), "ctx.getThread().stop()"),
        (format!(r"{vu}id\b"), "ctx.getThread().getThreadName()"),
        (format!(r"{vu}name\b"), "ctx.getThreadGroup().getName()"),
        (r"\blogger\s*\.\s*fatal\s*\(".into(), "log.error("),
        (
            r"\blogger\s*\.\s*isFatalEnabled\b".into(),
            "log.isErrorEnabled",
        ),
        (r"\blogger\s*\.".into(), "log."),
        (
            format!(r"{c}variableManager\s*\.\s*parseString\s*\("),
            "String(",
        ),
    ];
    for (pattern, replacement) in substitutions {
        out = regex::Regex::new(&pattern)
            .expect("pattern")
            .replace_all(&out, regex::NoExpand(replacement))
            .into_owned();
    }
    out
}

fn script(tree: &mut N, p: &Project, n: &N, ctx: &Ctx, on: bool, notes: &mut Vec<Note>) {
    let name = n.a("name", "JavaScript");
    let filename = n.a("filename", "");
    let script = match p.script(filename) {
        Some(source) => format!(
            "// NeoLoad JavaScript action '{name}' ({}): the NeoLoad API calls are written as the JMeter script API.\n{}",
            basename(filename),
            translate_script(&source)
        ),
        None => {
            ctx.note(
                notes,
                n,
                format!("the script file `{filename}` is not in the project"),
            );
            format!(
                "// NeoLoad JavaScript action '{name}'.\n// The script file '{filename}' was not in the project: write the script here.\nthrow new Error('NeoLoad script {} is missing');",
                basename(filename)
            )
        }
    };
    let mut js = element("JSR223Sampler", "TestBeanGUI", name, on);
    js.prop(
        "stringProp",
        "TestPlan.comments",
        "Migrated from a NeoLoad JavaScript action.",
    );
    for (k, v) in [
        ("cacheKey", "true"),
        ("filename", ""),
        ("parameters", ""),
        ("script", script.as_str()),
        ("scriptLanguage", "javascript"),
    ] {
        js.prop("stringProp", k, v);
    }
    pair(tree, js, empty());
}

/// The connection id of a WebSocket channel: its name, or with its uid when another channel
/// has the same name.
fn socket_id(p: &Project, uid: &str) -> String {
    let Some(channel) = p.by_uid.get(uid) else {
        return format!("websocket-{uid}");
    };
    let name = channel.a("name", "websocket");
    let shared = p
        .by_uid
        .values()
        .filter(|n| n.tag == "websocket-channel-action" && n.a("name", "") == name)
        .count()
        > 1;
    if shared {
        format!("{name}-{}", uid.chars().take(8).collect::<String>())
    } else {
        name.to_owned()
    }
}

/// A WebSocket channel: the upgrade request to its server and path, with the recorded headers
/// that are not the handshake's own.
fn websocket_connect(tree: &mut N, p: &Project, n: &N, ctx: &Ctx, on: bool, notes: &mut Vec<Note>) {
    let Some(server) = p.servers.get(n.a("serverUid", "")) else {
        ctx.note(
            notes,
            n,
            format!(
                "the server `{}` is not in the project",
                n.a("serverUid", "")
            ),
        );
        return;
    };
    let secure = server.a("ssl", "false") == "true";
    let port = server.a("port", "");
    let port = if port.is_empty() || (secure && port == "443") || (!secure && port == "80") {
        String::new()
    } else {
        format!(":{port}")
    };
    let mut url = format!(
        "{}://{}{port}{}",
        if secure { "wss" } else { "ws" },
        server.a("hostname", ""),
        n.a("path", "/")
    );
    let query = query_string(
        n.all("parameter")
            .chain(n.all("urlPostParameter"))
            .collect(),
    );
    if !query.is_empty() {
        url.push(if url.contains('?') { '&' } else { '?' });
        url.push_str(&query);
    }
    let mut connect = element(
        "WebSocketConnectSampler",
        "TestBeanGUI",
        n.a("name", "WebSocket Connect"),
        on,
    );
    connect.prop("stringProp", "sessionName", socket_id(p, n.a("uid", "")));
    connect.prop("stringProp", "url", url);
    let mut list = property("collectionProp", "headers", "");
    for (name, value) in headers(n) {
        let handshake = name.to_lowercase();
        if matches!(
            handshake.as_str(),
            "connection"
                | "upgrade"
                | "sec-websocket-key"
                | "sec-websocket-version"
                | "sec-websocket-extensions"
        ) || ctx
            .common
            .iter()
            .any(|(c, _)| c.eq_ignore_ascii_case(&name))
        {
            continue;
        }
        let mut header = N::new("elementProp")
            .with("name", "")
            .with("elementType", "Header");
        header.prop("stringProp", "Header.name", name);
        header.prop("stringProp", "Header.value", value);
        list.children.push(header);
    }
    if !list.children.is_empty() {
        connect.children.push(list);
    }
    pair(tree, connect, empty());
}

/// A WebSocket message on its channel: text to send, or the close of the channel.
fn websocket_message(tree: &mut N, p: &Project, n: &N, ctx: &Ctx, on: bool, notes: &mut Vec<Note>) {
    let socket = socket_id(p, n.a("websocket-channel-uid", ""));
    let name = n.a("name", "WebSocket message");
    match n.a("websocket-body-type", "TEXT") {
        "CLOSE" => {
            let mut close = element("WebSocketCloseSampler", "TestBeanGUI", name, on);
            close.prop("stringProp", "sessionName", socket);
            pair(tree, close, empty());
        }
        kind => {
            if kind != "TEXT" {
                ctx.review(notes, n, format!("the {kind} message is sent as text"));
            }
            let mut send = element("WebSocketSendWaitSampler", "TestBeanGUI", name, on);
            send.prop("stringProp", "sessionName", socket);
            send.prop("stringProp", "payload", raw_body(n).unwrap_or_default());
            // NeoLoad's synchronous message waits for the next one in return.
            let wait = n.a("synchronous-type", "ASYNCHRONOUS") != "ASYNCHRONOUS";
            send.prop(
                "stringProp",
                "action",
                if wait { "Send and Wait" } else { "Send only" },
            );
            send.prop("stringProp", "waitMode", "Next message");
            send.prop("boolProp", "binary", false);
            pair(tree, send, empty());
        }
    }
}

/// A shared container's call: a module controller on its controller.
fn module(name: &str, on: bool) -> N {
    let mut module = element("ModuleController", "ModuleControllerGui", name, on);
    let mut path = property("collectionProp", "ModuleController.node_path", "");
    for (i, part) in [PLAN, FRAGMENTS, name].into_iter().enumerate() {
        path.prop("stringProp", &i.to_string(), part);
    }
    module.children.push(path);
    module
}

const PLAN: &str = "NeoLoad Conversion";
const FRAGMENTS: &str = "Shared Containers";

fn flow(
    p: &Project,
    items: Vec<&N>,
    tree: &mut N,
    ctx: &Ctx,
    depth: usize,
    notes: &mut Vec<Note>,
) -> Result<(), Error> {
    if depth > 64 {
        return Err("the NeoLoad action graph nests deeper than 64 levels".into());
    }
    for n in items {
        let on = ctx.enabled && enabled(n);
        let next = ctx.inside(n, on);
        match n.tag.as_str() {
            "delay-action" => pause(
                tree,
                num(n, "duration"),
                0,
                &format!("NeoLoad delay: {}", n.a("name", "")),
                on,
            ),
            // SOAP, media and plugin requests are requests as recorded.
            "http-action" | "http-soap-action" | "http-media-action" => {
                sampler(tree, p, n, ctx, on, notes)
            }
            "http-plugin-action" => {
                ctx.review(
                    notes,
                    n,
                    format!(
                        "the {} plugin request is sent as recorded; NeoLoad rebuilt its body",
                        n.a("plugin", "")
                    ),
                );
                sampler(tree, p, n, ctx, on, notes)
            }
            "switch-container" => {
                // Cases as conditions in turn; NeoLoad runs the first case that equals.
                let value = n.a("condition", "");
                let cases: Vec<&N> = n.all("case-statement").collect();
                let mut kids = empty();
                for case in &cases {
                    let refs = p.refs(case);
                    if refs.is_empty() {
                        continue;
                    }
                    if case.a("case-break", "true") == "false" {
                        ctx.review(notes, n, format!("the case `{}` falls through to the next in NeoLoad; here it does not", case.a("case-value", "")));
                    }
                    let mut controller = element(
                        "IfController",
                        "IfControllerPanel",
                        &format!("case {}", case.a("case-value", "")),
                        on,
                    );
                    switch_condition(&mut controller, value, &[case.a("case-value", "")], false);
                    let mut inner = empty();
                    flow(p, refs, &mut inner, &next, depth + 1, notes)?;
                    pair(&mut kids, controller, inner);
                }
                if let Some(default) = n.child("default-statement") {
                    let refs = p.refs(default);
                    if !refs.is_empty() {
                        let values: Vec<&str> =
                            cases.iter().map(|c| c.a("case-value", "")).collect();
                        let mut controller =
                            element("IfController", "IfControllerPanel", "default", on);
                        switch_condition(&mut controller, value, &values, true);
                        let mut inner = empty();
                        flow(p, refs, &mut inner, &next, depth + 1, notes)?;
                        pair(&mut kids, controller, inner);
                    }
                }
                let group = element(
                    "GenericController",
                    "LogicControllerGui",
                    n.a("name", "switch"),
                    on,
                );
                pair(tree, group, kids);
            }
            "fork-action" => {
                // NeoLoad runs the fork beside the user until it is done.
                let mut fork = element(
                    "ForkController",
                    "ForkControllerGui",
                    n.a("name", "Fork"),
                    on,
                );
                fork.prop(
                    "stringProp",
                    "ForkController.iteration_end_action",
                    "KEEP_RUNNING",
                );
                if n.a("copyVariables", "false") == "false" {
                    ctx.review(
                        notes,
                        n,
                        "NeoLoad gave the fork its own variables; here it shares the user's",
                    );
                }
                let mut kids = empty();
                flow(p, p.refs(n), &mut kids, &next, depth + 1, notes)?;
                pair(tree, fork, kids);
            }
            "try-action" => {
                let refs = n
                    .child("try-container")
                    .map(|c| p.refs(c))
                    .unwrap_or_default();
                let mut kids = empty();
                flow(p, refs, &mut kids, &next, depth + 1, notes)?;
                pair(
                    tree,
                    element(
                        "GenericController",
                        "LogicControllerGui",
                        n.a("name", "try"),
                        on,
                    ),
                    kids,
                );
                if n.child("catch-container")
                    .is_some_and(|c| !p.refs(c).is_empty())
                {
                    ctx.note(notes, n, "the catch container is not converted: the try steps run, and an error goes by the flow's error policy");
                }
            }
            "http-page" => {
                let requests = p.pages(n);
                // The page's main request, then its resources side by side as a browser loads them.
                for (i, a) in requests.iter().enumerate() {
                    if i == 1 && requests.len() > 2 {
                        let mut kids = empty();
                        for a in &requests[1..] {
                            sampler(&mut kids, p, a, &next, on && enabled(a), notes);
                        }
                        let mut parallel = element(
                            "ParallelController",
                            "ParallelControllerGui",
                            n.a("name", "Page Resources"),
                            on,
                        );
                        parallel.prop("intProp", "ParallelController.max_parallel", 6);
                        pair(tree, parallel, kids);
                        break;
                    }
                    sampler(tree, p, a, &next, on && enabled(a), notes);
                }
                let (d, r) = delay(&ctx.think, num(n, "thinkTime"));
                pause(
                    tree,
                    d,
                    r,
                    &format!("NeoLoad think time after page {}", n.a("name", "/")),
                    on,
                );
            }
            "js-action" => script(tree, p, n, ctx, on, notes),
            "basic-logical-action-container" => match ctx.fragments.get(n.a("uid", "")) {
                Some(name) => pair(tree, module(name, on), empty()),
                None => {
                    let mut kids = empty();
                    flow(p, p.refs(n), &mut kids, &next, depth + 1, notes)?;
                    pair(tree, transaction(p, n, on), kids);
                }
            },
            "random-logical-action-container" => {
                // One child per pass, by weight when the container weighs them.
                let refs: Vec<(&N, f64)> = n
                    .children
                    .iter()
                    .filter_map(|r| match r.tag.as_str() {
                        "weighted-embedded-action" => p
                            .by_uid
                            .get(r.a("uid", ""))
                            .map(|t| (t, r.a("weight", "1").parse().unwrap_or(1.0))),
                        "embedded-action" => p.by_uid.get(r.text.trim()).map(|t| (t, 1.0)),
                        _ => None,
                    })
                    .collect();
                let weighted = n.a("weightsEnabled", "false") == "true";
                let mut controller = if weighted {
                    let mut c = element(
                        "WeightedSwitchController",
                        "WeightedSwitchControllerGui",
                        n.a("name", "Random"),
                        on,
                    );
                    let mut rows = property("collectionProp", "Weights", "");
                    for (i, (target, weight)) in refs.iter().enumerate() {
                        let mut row = property("collectionProp", &i.to_string(), "");
                        row.prop("stringProp", "0", weight);
                        row.prop("stringProp", "1", target.a("name", ""));
                        row.prop("stringProp", "2", enabled(target));
                        rows.children.push(row);
                    }
                    c.children.push(rows);
                    c
                } else {
                    element(
                        "RandomController",
                        "RandomControlGui",
                        n.a("name", "Random"),
                        on,
                    )
                };
                controller.prop("intProp", "InterleaveControl.style", 1);
                let mut kids = empty();
                for (target, _) in refs {
                    // Each choice is one element: what a page or an if becomes is wrapped.
                    let mut choice = empty();
                    flow(p, vec![target], &mut choice, &next, depth + 1, notes)?;
                    if choice.children.len() == 2 {
                        kids.children.append(&mut choice.children);
                    } else if !choice.children.is_empty() {
                        let group = element(
                            "GenericController",
                            "LogicControllerGui",
                            target.a("name", "Choice"),
                            on && enabled(target),
                        );
                        pair(&mut kids, group, choice);
                    }
                }
                pair(tree, controller, kids);
            }
            "loop-action" => {
                let mut controller = element(
                    "LoopController",
                    "LoopControlPanel",
                    n.a("name", "Loop Controller"),
                    on,
                );
                controller.prop("boolProp", "LoopController.continue_forever", false);
                controller.prop("stringProp", "LoopController.loops", n.a("loop", "1"));
                let mut kids = empty();
                flow(p, p.refs(n), &mut kids, &next, depth + 1, notes)?;
                pair(tree, controller, kids);
            }
            // A loop on nothing would only spin.
            "while-action" if p.refs(n).is_empty() => {
                ctx.note(notes, n, "the loop holds no actions, so it is left out")
            }
            "while-action" => {
                let mut controller = element(
                    "WhileController",
                    "WhileControllerGui",
                    n.a("name", "While Controller"),
                    on,
                );
                conditions(&mut controller, "WhileController", n, false, ctx, notes);
                let mut kids = empty();
                flow(p, p.refs(n), &mut kids, &next, depth + 1, notes)?;
                pair(tree, controller, kids);
            }
            "if-action" => {
                for (branch, negate) in [("then-container", false), ("else-container", true)] {
                    let refs = n.child(branch).map(|n| p.refs(n)).unwrap_or_default();
                    if refs.is_empty() {
                        continue;
                    }
                    let name = n.a("name", "If");
                    let mut controller = element(
                        "IfController",
                        "IfControllerPanel",
                        &if negate {
                            format!("{name} (else)")
                        } else {
                            name.to_owned()
                        },
                        on,
                    );
                    conditions(&mut controller, "IfController", n, negate, ctx, notes);
                    controller.prop("boolProp", "IfController.evaluateAll", false);
                    controller.prop("boolProp", "IfController.useExpression", true);
                    let mut kids = empty();
                    flow(p, refs, &mut kids, &next, depth + 1, notes)?;
                    pair(tree, controller, kids);
                }
            }
            "gotonext-action" => stop(tree, n, 3, on),
            "stopvu-action" => stop(tree, n, 0, on),
            "websocket-channel-action" => websocket_connect(tree, p, n, ctx, on, notes),
            "websocket-action" => websocket_message(tree, p, n, ctx, on, notes),
            "http-dynamic-resources-action" => {
                ctx.note(notes, n, "dynamic resources are not converted")
            }
            other => ctx.note(
                notes,
                n,
                format!("the NeoLoad action `{other}` is not converted"),
            ),
        }
    }
    Ok(())
}

/// Whether a plan can name a variable so: a letter or `_` first, then letters, digits, `_`,
/// and inside also `-` and `.`.
fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        && !name.ends_with(['-', '.'])
}

/// NeoLoad names some variables as no plan can (`200spaces`, `my var`): each is renamed where
/// it is defined and where `${...}` reads it.
fn rename_variables(p: &Project, doc: &mut N, notes: &mut Vec<Note>) {
    let mut names: BTreeSet<&str> = p
        .root
        .children
        .iter()
        .filter(|v| v.tag.starts_with("variable-"))
        .map(|v| v.a("name", ""))
        .collect();
    fn extractors<'a>(n: &'a N, out: &mut BTreeSet<&'a str>) {
        if n.tag == "variable-extractor" {
            out.insert(n.a("name", ""));
        }
        n.children.iter().for_each(|c| extractors(c, out));
    }
    extractors(&p.root, &mut names);
    let mut renames = BTreeMap::new();
    let mut taken: BTreeSet<String> = names.iter().map(|n| (*n).to_owned()).collect();
    for name in names
        .into_iter()
        .filter(|n| !n.is_empty() && !valid_name(n))
    {
        let base: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let base = format!("_{}", base.trim_start_matches('_'));
        let new = (1..)
            .map(|i| {
                if i == 1 {
                    base.clone()
                } else {
                    format!("{base}_{i}")
                }
            })
            .find(|n| !taken.contains(n))
            .expect("a free name");
        taken.insert(new.clone());
        notes.push(Note {
            element: "neoload:variable".into(),
            path: name.into(),
            reason: format!("`{name}` is not a name a plan can have; it is `{new}`"),
            review: true,
        });
        renames.insert(name.to_owned(), new);
    }
    if renames.is_empty() {
        return;
    }
    // The properties that define a variable by its name.
    const DEFINES: [&str; 6] = [
        "Argument.name",
        "RegexExtractor.refname",
        "JSONPostProcessor.referenceNames",
        "variableName",
        "CounterConfig.name",
        "variableNames",
    ];
    fn walk(n: &mut N, renames: &BTreeMap<String, String>, in_names: bool) {
        let defines = n.tag == "stringProp" && (in_names || DEFINES.contains(&n.a("name", "")));
        if defines {
            n.text = n
                .text
                .split(',')
                .map(|item| {
                    let (head, rest) = item
                        .split_once('.')
                        .map_or((item, None), |(h, r)| (h, Some(r)));
                    match (renames.get(item), renames.get(head), rest) {
                        (Some(new), _, _) => new.clone(),
                        (None, Some(new), Some(rest)) => format!("{new}.{rest}"),
                        _ => item.to_owned(),
                    }
                })
                .collect::<Vec<_>>()
                .join(",");
        }
        if n.tag == "elementProp"
            && n.a("elementType", "") == "Argument"
            && let Some(new) = renames.get(n.a("name", ""))
        {
            n.attrs.insert("name".into(), new.clone());
        }
        let names = n.a("name", "") == "UserParameters.names";
        for c in &mut n.children {
            walk(c, renames, names);
        }
    }
    walk(doc, &renames, false);
    let mut uses = BTreeMap::new();
    for (old, new) in &renames {
        uses.insert(format!("${{{old}}}"), format!("${{{new}}}"));
        uses.insert(format!("${{{old}."), format!("${{{new}."));
    }
    doc.replace(&uses);
}

/// A NeoLoad date pattern as the Java pattern the plan's time functions take: `""` for
/// milliseconds since the epoch, `/1000` for seconds. A single `X` (an offset in hours, which
/// the runtime cannot write) becomes `XXX`, taking a quoted `':00'` after it along. Gives
/// whether the pattern changed.
fn date_pattern(raw: &str) -> (String, bool) {
    match raw.trim().to_ascii_lowercase().as_str() {
        "milliseconds since the unix epoch" => return (String::new(), false),
        "seconds since the unix epoch" => return ("/1000".into(), false),
        _ => {}
    }
    let chars: Vec<char> = raw.chars().collect();
    let (mut out, mut quoted, mut changed, mut i) = (String::new(), false, false, 0);
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            quoted = !quoted;
        } else if c == 'X'
            && !quoted
            && chars.get(i + 1) != Some(&'X')
            && (i == 0 || chars[i - 1] != 'X')
        {
            out.push_str("XXX");
            changed = true;
            i += 1;
            let rest: String = chars[i..].iter().collect();
            if rest.starts_with("':00'") {
                i += 5;
            }
            continue;
        }
        out.push(c);
        i += 1;
    }
    (out, changed)
}

/// A NeoLoad date offset (`inc-type`, the field of a Java calendar it adds to) as an ISO
/// duration.
fn date_offset(kind: &str, amount: i64) -> Option<String> {
    Some(match kind {
        "-1" => format!("PT{}S", amount as f64 / 1000.),
        "0" => format!("PT{amount}S"),
        "1" => format!("PT{amount}M"),
        "2" => format!("PT{amount}H"),
        "3" => format!("P{amount}D"),
        "4" => format!("P{amount}M"),
        "5" => format!("P{amount}Y"),
        _ => return None,
    })
}

/// The variables NeoLoad computes, as JMeter generators and per-iteration values. A list
/// variable becomes a data file; what has no counterpart is noted. Gives the values NeoLoad
/// computes anew at each use or request, as the JMeter function to write at each `${name}`.
fn variables(
    p: &Project,
    tree: &mut N,
    constants: &mut N,
    files: &mut Vec<(String, Vec<u8>)>,
    notes: &mut Vec<Note>,
) -> BTreeMap<String, String> {
    let mut computed: Vec<(String, String)> = Vec::new();
    let mut inline = BTreeMap::new();
    for v in &p.root.children {
        let name = v.a("name", "");
        let mut note = |reason: String, review: bool| {
            notes.push(Note {
                element: format!("neoload:{}", v.tag),
                path: name.into(),
                reason,
                review,
            })
        };
        // NeoLoad's policy says when a value changes: each use (0), request (1), page (2), user
        // (3) or iteration (4).
        let policy = || {
            format!(
                "NeoLoad changes `{name}` by its own policy ({}); here it changes each iteration",
                v.a("policy", "?")
            )
        };
        // A computed value: at each use when NeoLoad changes it at each use or request, set at
        // the start of each iteration otherwise.
        let mut compute = |value: String, note: &mut dyn FnMut(String, bool)| {
            match v.a("policy", "0") {
                "0" | "1" => {
                    inline.insert(format!("${{{name}}}"), value.clone());
                }
                "4" => {}
                _ => note(policy(), true),
            }
            computed.push((name.to_owned(), value));
        };
        match v.tag.as_str() {
            "variable-constant" | "variable-file" | "variable-modifier-action" => {}
            "variable-password" => {
                constants.children.push(argument(name, ""));
                note(
                    format!(
                        "the password `{name}` is encrypted in NeoLoad; set its value in the profile"
                    ),
                    true,
                );
            }
            "variable-random-number" => {
                let mut e = element("RandomVariableConfig", "TestBeanGUI", name, true);
                for (k, val) in [
                    ("variableName", name),
                    ("minimumValue", v.a("min-value", "0")),
                    ("maximumValue", v.a("max-value", "100")),
                    ("outputFormat", ""),
                    ("randomSeed", ""),
                ] {
                    e.prop("stringProp", k, val);
                }
                e.prop("boolProp", "perThread", true);
                pair(tree, e, empty());
                note(policy(), true);
            }
            "variable-counter" => {
                let mut e = element("CounterConfig", "CounterConfigGui", name, true);
                for (k, val) in [
                    ("CounterConfig.start", v.a("starting", "1")),
                    ("CounterConfig.end", v.a("max", "")),
                    ("CounterConfig.incr", v.a("inc", "1")),
                    ("CounterConfig.name", name),
                    ("CounterConfig.format", ""),
                ] {
                    e.prop("stringProp", k, val);
                }
                e.prop("boolProp", "CounterConfig.per_user", false);
                pair(tree, e, empty());
                note(policy(), true);
            }
            "variable-random-string" => {
                let length = v.a("max-lenght", v.a("min-lenght", "10"));
                if v.a("min-lenght", length) != length {
                    note(
                        format!(
                            "`{name}` is {length} characters long; NeoLoad varied it from {}",
                            v.a("min-lenght", "")
                        ),
                        true,
                    );
                }
                compute(
                    format!(
                        "${{__RandomString({length},abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789)}}"
                    ),
                    &mut note,
                );
            }
            "variable-random-uuid" => {
                let uuid = "${__UUID()}".to_owned();
                compute(
                    if v.a("isUpperCase", "false") == "true" {
                        format!("${{__uppercase({uuid})}}")
                    } else {
                        uuid
                    },
                    &mut note,
                );
            }
            "variable-currentdate" => {
                // A Java date pattern, as JMeter's time functions take it.
                let raw = v.a("pattern", "yyyy-MM-dd");
                let (pattern, changed) = date_pattern(raw);
                if changed {
                    note(
                        format!("the date pattern `{raw}` of `{name}` is written `{pattern}`"),
                        true,
                    );
                }
                let pattern = pattern.replace(',', "\\,");
                let amount = num(v, "inc-value");
                let value = match date_offset(v.a("inc-type", "0"), amount) {
                    _ if amount == 0 => format!("${{__time({pattern})}}"),
                    Some(shift) => format!("${{__timeShift({pattern},,{shift},,)}}"),
                    None => {
                        note(
                            format!(
                                "the offset of `{name}` (type {}) is not converted",
                                v.a("inc-type", "")
                            ),
                            false,
                        );
                        format!("${{__time({pattern})}}")
                    }
                };
                compute(value, &mut note);
            }
            "variable-list" => match list_values(v) {
                Some(rows) => {
                    let mut columns: Vec<&N> = v.all("column").collect();
                    columns.sort_by_key(|n| num(n, "number"));
                    let file = format!("neoload-list-{}.csv", name.replace(['/', '\\', ' '], "_"));
                    let csv: String = rows
                        .iter()
                        .map(|row| {
                            row.iter()
                                .map(|cell| csv_cell(cell))
                                .collect::<Vec<_>>()
                                .join(",")
                                + "\n"
                        })
                        .collect();
                    files.push((file.clone(), csv.into_bytes()));
                    let names = columns
                        .iter()
                        .map(|c| format!("{name}.{}", c.a("name", "")))
                        .collect::<Vec<_>>()
                        .join(",");
                    pair(
                        tree,
                        csv_data_set(name, &file, ",", &names, false, true, true),
                        empty(),
                    );
                }
                None => note(
                    format!(
                        "the values of the list `{name}` could not be read; define them in a data file"
                    ),
                    false,
                ),
            },
            tag if tag.starts_with("variable-") => note(
                format!(
                    "the {} variable `{name}` is not converted; define it in the flow",
                    tag.trim_start_matches("variable-")
                ),
                false,
            ),
            _ => {}
        }
    }
    if !computed.is_empty() {
        // Values computed once per iteration, before the flow's first step.
        let mut e = element(
            "UserParameters",
            "UserParametersGui",
            "NeoLoad variables",
            true,
        );
        let mut names = property("collectionProp", "UserParameters.names", "");
        let mut row = property("collectionProp", "1", "");
        for (i, (name, value)) in computed.iter().enumerate() {
            names.prop("stringProp", &i.to_string(), name);
            row.prop("stringProp", &i.to_string(), value);
        }
        let mut rows = property("collectionProp", "UserParameters.thread_values", "");
        rows.children.push(row);
        e.children.push(names);
        e.children.push(rows);
        e.prop("boolProp", "UserParameters.per_iteration", true);
        pair(tree, e, empty());
    }
    inline
}

fn argument(name: &str, value: &str) -> N {
    let mut arg = N::new("elementProp")
        .with("name", name)
        .with("elementType", "Argument");
    arg.prop("stringProp", "Argument.name", name);
    arg.prop("stringProp", "Argument.value", value);
    arg.prop("stringProp", "Argument.metadata", "=");
    arg
}

fn csv_cell(cell: &str) -> String {
    if cell.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", cell.replace('"', "\"\""))
    } else {
        cell.to_owned()
    }
}

fn csv_data_set(
    name: &str,
    file: &str,
    delimiter: &str,
    names: &str,
    header: bool,
    cycle: bool,
    quoted: bool,
) -> N {
    let mut csv = element("CSVDataSet", "TestBeanGUI", name, true);
    for (k, text) in [
        ("delimiter", delimiter),
        ("fileEncoding", "UTF-8"),
        ("filename", basename(file)),
        ("shareMode", "shareMode.all"),
        ("variableNames", names),
    ] {
        csv.prop("stringProp", k, text);
    }
    // NeoLoad's "use first line" takes the column names from it, so it is not data.
    for (k, b) in [
        ("ignoreFirstLine", header),
        ("quotedData", quoted),
        ("recycle", cycle),
        ("stopThread", !cycle),
    ] {
        csv.prop("boolProp", k, b);
    }
    csv
}

/// The rows of a list variable, which NeoLoad stores as a serialized Java `String[][]`.
fn list_values(v: &N) -> Option<Vec<Vec<String>>> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(
            v.child("values")?
                .text
                .split_whitespace()
                .collect::<String>(),
        )
        .ok()?;
    super::java::string_table(&bytes)
}

fn base(options: &Options) -> N {
    let mut plan = element("TestPlan", "TestPlanGui", PLAN, true);
    plan.prop("boolProp", "TestPlan.functional_mode", false);
    plan.prop("boolProp", "TestPlan.serialize_threadgroups", false);
    let mut vars = N::new("elementProp")
        .with("name", "TestPlan.user_defined_variables")
        .with("elementType", "Arguments")
        .with("guiclass", "ArgumentsPanel")
        .with("testclass", "Arguments")
        .with("testname", "User Defined Variables")
        .with("enabled", "true");
    vars.children
        .push(property("collectionProp", "Arguments.arguments", ""));
    plan.children.push(vars);
    let mut defaults = element(
        "ConfigTestElement",
        "HttpDefaultsGui",
        "HTTP Request Defaults",
        true,
    );
    let mut arguments = N::new("elementProp")
        .with("name", "HTTPsampler.Arguments")
        .with("elementType", "Arguments");
    arguments
        .children
        .push(property("collectionProp", "Arguments.arguments", ""));
    defaults.children.push(arguments);
    defaults.prop(
        "stringProp",
        "HTTPSampler.connect_timeout",
        options.connect_timeout_ms,
    );
    defaults.prop(
        "stringProp",
        "HTTPSampler.response_timeout",
        options.response_timeout_ms,
    );
    let mut cookies = element("CookieManager", "CookiePanel", "HTTP Cookie Manager", true);
    cookies
        .children
        .push(property("collectionProp", "CookieManager.cookies", ""));
    cookies.prop("boolProp", "CookieManager.clearEachIteration", true);
    let mut tree = empty();
    pair(&mut tree, defaults, empty());
    pair(&mut tree, cookies, empty());
    let mut top = empty();
    pair(&mut top, plan, tree);
    let mut doc = N::new("jmeterTestPlan")
        .with("version", "1.2")
        .with("properties", "5.0");
    doc.children.push(top);
    doc
}

pub(super) fn jmx(
    p: &Project,
    options: &Options,
    notes: &mut Vec<Note>,
    files: &mut Vec<(String, Vec<u8>)>,
    progress: crate::ImportProgress<'_>,
) -> Result<String, Error> {
    let users = p.users(&options.user_paths)?;
    let mut doc = base(options);
    let top = &mut doc.children[0];
    let (plan, tree) = top.children.split_at_mut(1);
    let tree = &mut tree[0];
    let constants = plan[0]
        .children
        .iter_mut()
        .find(|n| n.a("name", "") == "TestPlan.user_defined_variables")
        .and_then(|n| n.children.first_mut())
        .expect("the plan's variables");
    for v in p
        .root
        .all("variable-constant")
        .filter(|n| !n.a("name", "").is_empty())
    {
        let value = v.attrs.get("constantValue").or(v.attrs.get("value"));
        constants.children.push(argument(
            v.a("name", ""),
            value.map(String::as_str).unwrap_or(""),
        ));
    }
    for v in p.root.all("variable-file") {
        let name = v.a("name", "variable");
        let mut columns: Vec<&N> = v.all("column").collect();
        columns.sort_by_key(|n| num(n, "number"));
        let names = columns
            .iter()
            .map(|n| format!("{name}.{}", n.a("name", "")))
            .collect::<Vec<_>>()
            .join(",");
        let csv = csv_data_set(
            name,
            v.a("filename", ""),
            v.a("delimiters", ","),
            &names,
            v.a("useFirstLine", "false") == "true",
            v.a("whenOutOfValues", "CYCLE_VALUES") == "CYCLE_VALUES",
            false,
        );
        pair(tree, csv, empty());
    }
    let inline = variables(p, tree, constants, files, notes);
    let shared: BTreeSet<String> = p
        .root
        .all("shared-element")
        .map(|n| n.text.trim().to_owned())
        .collect();
    let mut used: Vec<&N> = vec![];
    for vu in &users {
        for n in p.all_actions(vu)? {
            if n.tag == "basic-logical-action-container"
                && shared.contains(n.a("uid", ""))
                && !used.iter().any(|x| x.a("uid", "") == n.a("uid", ""))
            {
                used.push(n);
            }
        }
    }
    // Shared containers by name; two of one name would make one module call ambiguous.
    let mut fragments = BTreeMap::new();
    let mut taken = BTreeSet::new();
    for n in &used {
        let base = n.a("name", "Shared");
        let name = (1..)
            .map(|i| {
                if i == 1 {
                    base.to_owned()
                } else {
                    format!("{base} {i}")
                }
            })
            .find(|name| taken.insert(name.clone()))
            .expect("a free name");
        fragments.insert(n.a("uid", "").to_owned(), name);
    }
    // The headers every request sends alike, once for the whole plan. They are the same for
    // every caller of a shared container, so each container converts once.
    let mut http = Vec::new();
    for vu in &users {
        for n in p.all_actions(vu)? {
            match n.tag.as_str() {
                "http-page" => http.extend(p.pages(n)),
                "http-action" => http.push(n),
                _ => {}
            }
        }
    }
    let common = common(&http);
    if !common.is_empty() {
        pair(tree, header_manager(&common, "Common Headers"), empty());
    }
    if !used.is_empty() {
        // A controller outside the thread groups runs where a module controller calls it.
        let mut holder = empty();
        let ctx = Ctx {
            common: common.clone(),
            enabled: true,
            think: think(p, None),
            fragments: fragments.clone(),
            path: vec![FRAGMENTS.into()],
        };
        for n in &used {
            let mut kids = empty();
            flow(
                p,
                p.refs(n),
                &mut kids,
                &ctx.inside(n, enabled(n)),
                0,
                notes,
            )?;
            let mut container = transaction(p, n, enabled(n));
            container
                .attrs
                .insert("testname".into(), fragments[n.a("uid", "")].clone());
            pair(&mut holder, container, kids);
        }
        pair(
            tree,
            element("GenericController", "LogicControllerGui", FRAGMENTS, true),
            holder,
        );
    }
    let mut replacements = BTreeMap::new();
    let total = users.len();
    progress.count("Converting User Paths", 0, total);
    for (index, vu) in users.into_iter().enumerate() {
        let actions = p.all_actions(vu)?;
        for n in &actions {
            if n.tag == "loop-action" {
                let name = n.a("name", "Loop Controller");
                replacements.insert(
                    format!("${{{name}_counter}}"),
                    format!("${{__jm__{name}__idx}}"),
                );
            }
        }
        let uid = vu.a("uid", "UserPath");
        let ctx = Ctx {
            common: common.clone(),
            enabled: enabled(vu),
            think: think(p, Some(vu)),
            fragments: fragments.clone(),
            path: vec![uid.into()],
        };
        let mut group = element(
            "ThreadGroup",
            "ThreadGroupGui",
            vu.a("name", uid),
            enabled(vu),
        );
        let policy = match vu.a("errorPolicy", "DO_NOTHING") {
            // A new user starts in place of the one that stopped: the next iteration.
            "GO_TO_NEXT_ITERATION" | "STOP_AND_START" => "startnextloop",
            "STOP_VIRTUAL_USER" | "ABORT_VIRTUAL_USER" => "stopthread",
            "STOP_TEST" => "stoptest",
            _ => "continue",
        };
        for (k, v) in [
            ("on_sample_error", policy),
            ("num_threads", "1"),
            ("ramp_time", "1"),
            ("duration", ""),
            ("delay", ""),
        ] {
            group.prop("stringProp", &format!("ThreadGroup.{k}"), v);
        }
        group.prop("boolProp", "ThreadGroup.scheduler", false);
        group.prop("boolProp", "ThreadGroup.same_user_on_next_iteration", true);
        // Pacing: the least time from the start of one iteration to the next.
        if let Some(container) = vu.child("actions-container") {
            match container.a("pacingMode", "MODE_NO_PACING") {
                "MODE_PACING_SIMPLE" | "MODE_CONSTANT_PACING"
                    if seconds_ms(container, "pacingValue") > 0 =>
                {
                    group.prop("stringProp", "ThreadGroup.pacingMode", "Fixed");
                    group.prop(
                        "stringProp",
                        "ThreadGroup.fixedPacing",
                        seconds_ms(container, "pacingValue"),
                    );
                }
                "MODE_PACING_RANGE" => {
                    group.prop("stringProp", "ThreadGroup.pacingMode", "Random");
                    group.prop(
                        "stringProp",
                        "ThreadGroup.pacingMin",
                        seconds_ms(container, "pacingStart"),
                    );
                    group.prop(
                        "stringProp",
                        "ThreadGroup.pacingMax",
                        seconds_ms(container, "pacingEnd"),
                    );
                }
                "MODE_NO_PACING" | "MODE_PACING_SIMPLE" | "MODE_CONSTANT_PACING" => {}
                other => notes.push(Note {
                    element: "neoload:actions-container".into(),
                    path: uid.into(),
                    reason: format!("the pacing mode `{other}` is not converted"),
                    review: false,
                }),
            }
        }
        let mut loops = element("elementProp", "LoopControlPanel", "Loop Controller", true)
            .with("name", "ThreadGroup.main_controller")
            .with("elementType", "LoopController")
            .with("testclass", "LoopController");
        loops.prop("boolProp", "LoopController.continue_forever", false);
        loops.prop("stringProp", "LoopController.loops", 1);
        group.children.push(loops);
        let mut kids = empty();
        // NeoLoad runs the init container once when a user starts.
        let init = p.container(vu, "init-container");
        if !init.is_empty() {
            let mut once = element(
                "OnceOnlyController",
                "OnceOnlyControllerGui",
                "Init",
                enabled(vu),
            );
            once.prop(
                "stringProp",
                "TestPlan.comments",
                "The NeoLoad init container: once per user",
            );
            let mut inner = empty();
            flow(p, init, &mut inner, &ctx, 0, notes)?;
            pair(&mut kids, once, inner);
        }
        flow(
            p,
            p.container(vu, "actions-container"),
            &mut kids,
            &ctx,
            0,
            notes,
        )?;
        for n in p.container(vu, "end-container") {
            ctx.note(notes, n, "the end container runs when a user stops; the flow has no such place, so it is not converted");
        }
        pair(tree, group, kids);
        progress.count("Converting User Paths", index + 1, total);
    }
    progress.stage("Resolving variables and shared actions");
    doc.replace(&replacements);
    // What NeoLoad computes at each use, computed where it is used.
    doc.replace(&inline);
    rename_variables(p, &mut doc, notes);
    let mut out = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n".to_owned();
    doc.xml(&mut out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn operators_and_their_opposites() {
        for (neoload, ours, opposite) in [
            ("EQUALS", "equals", "not_equals"),
            ("DIFFERENT", "not_equals", "equals"),
            ("CONTAINS", "contains", "not_contains"),
            ("NOT_STARTS_WITH", "not_starts_with", "starts_with"),
            ("MATCH_REGEXP", "matches_regex", "not_matches_regex"),
            ("GREATER_THAN", "greater_than", "less_than_or_equal"),
            ("LESS_EQUAL", "less_than_or_equal", "greater_than"),
            ("EXISTS", "exists", "not_exists"),
        ] {
            assert_eq!(operator(neoload), (ours.to_owned(), true), "{neoload}");
            assert_eq!(negated(ours), opposite, "{neoload}");
        }
        assert!(!operator("SOUNDS_LIKE").1);
    }

    #[test]
    fn the_neoload_script_api_becomes_the_jmeter_one() {
        let out = translate_script(
            "var a = context.variableManager.getValue('a');\n\
             context.variableManager.setValue('b', a);\n\
             if (!a) context.fail('no a');\n\
             if (a == 1) context.fail(500, 'bad');\n\
             logger.fatal(context.currentVU.getCurrentIteration());",
        );
        assert!(out.contains("vars.get('a')"), "{out}");
        assert!(out.contains("vars.put('b', a)"), "{out}");
        assert!(
            out.contains(
                "SampleResult.setSuccessful(false); SampleResult.setResponseMessage('no a')"
            ),
            "{out}"
        );
        assert!(out.contains("SampleResult.setResponseCode(500)"), "{out}");
        assert!(out.contains("log.error(vars.getIteration())"), "{out}");
    }

    #[test]
    fn think_time_follows_the_scenario_policy_and_the_user_paths_range() {
        let think = |policy: &str, value, range| Think {
            policy: policy.into(),
            value,
            range,
        };
        assert_eq!(delay(&think("0", 0, None), 400), (400, 0));
        assert_eq!(delay(&think("1", 0, None), 400), (0, 0));
        assert_eq!(delay(&think("2", 250, None), 400), (250, 0));
        assert_eq!(delay(&think("0", 0, Some(25)), 400), (300, 200));
    }
}
